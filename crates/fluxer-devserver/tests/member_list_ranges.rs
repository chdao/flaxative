//! Large member lists and the server's subscription rules (member list ranges, #195; spec §3.7,
//! §8): the members of `[members.generate]` listed as the server lists them, the offline
//! threshold, the answer to each op 14 (nothing for equal ranges or a subset, else the
//! difference), the server's normalisation, the coalescing window of `[member_list]
//! coalesce_ms`, and a change deep in the list. The gateway is spoken to with a plain
//! WebSocket so that any ranges can be sent. Nothing here leaves the loopback interface.

use std::collections::HashMap;
use std::path::PathBuf;
use std::time::Duration;

use fluxer_devserver::DevServer;
use fluxer_proto::gateway::MemberListRange;
use fluxer_proto::{Snowflake, UserStatus};
use futures_util::{SinkExt, StreamExt};
use serde_json::{Value, json};
use tokio::net::TcpStream;
use tokio::time::Instant;
use tokio_tungstenite::WebSocketStream;
use tokio_tungstenite::tungstenite::Message;

const STEP: Duration = Duration::from_secs(15);
/// The "Forked" guild and its `#general`.
const FORKED: &str = "1554245914976059392";
const GENERAL: &str = "1554245923565993984";
/// The hoisted roles of `member_list_large`, highest first.
const STAFF: &str = "1558100000000000001";
const REGULARS: &str = "1558100000000000002";
const MODERATORS: &str = "1554245932155928576";
/// `member5002`, deep in "Online", whom the `member_list_large` timeline turns dnd.
const DEEP: &str = "1558000000000005002";
/// `member5001`, generated offline: hidden in `member_list_large`.
const HIDDEN: u64 = 1_558_000_000_000_005_001;
/// `member_list_stall`'s coalescing window.
const WINDOW: Duration = Duration::from_millis(400);

fn fixtures() -> PathBuf {
    PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../../fixtures")
}

fn token() -> String {
    let text = std::fs::read_to_string(fixtures().join("rest/login_ok.json")).unwrap();
    let login: Value = serde_json::from_str(&text).unwrap();
    login["token"].as_str().unwrap().to_owned()
}

/// Pages `first..=last` as ranges: `[[100 × first, 100 × first + 99], …]`.
fn pages(pages: impl IntoIterator<Item = u64>) -> Value {
    json!(
        pages
            .into_iter()
            .map(|page| [page * 100, page * 100 + 99])
            .collect::<Vec<_>>()
    )
}

/// The `range`s of an update's ops, in order.
fn op_ranges(update: &Value) -> Vec<[u64; 2]> {
    update["ops"]
        .as_array()
        .unwrap()
        .iter()
        .map(|op| serde_json::from_value(op["range"].clone()).unwrap())
        .collect()
}

/// One gateway session over a plain WebSocket, in plain JSON.
struct Client {
    ws: WebSocketStream<TcpStream>,
    /// Dispatches received while waiting for something else: `(t, d)`.
    seen: Vec<(String, Value)>,
}

impl Client {
    /// HELLO, IDENTIFY, READY.
    async fn connect(server: &DevServer) -> Self {
        let port = server.instance_url.port().unwrap();
        let stream = TcpStream::connect(("127.0.0.1", port)).await.unwrap();
        let url = format!("ws://127.0.0.1:{port}/gateway");
        let (ws, _) = tokio_tungstenite::client_async(url, stream).await.unwrap();
        let mut client = Self {
            ws,
            seen: Vec::new(),
        };
        assert_eq!(client.frame().await["op"], 10);
        client
            .send(2, json!({"token": token(), "properties": {}}))
            .await;
        client.dispatch("READY").await;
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

    /// Asks for `ranges` of `#general`'s member list.
    async fn request(&mut self, ranges: Value) {
        self.send(
            14,
            json!({"subscriptions": {FORKED: {"member_list_channels": {GENERAL: ranges}}}}),
        )
        .await;
    }

    /// Asks for `ranges` and returns the answer.
    async fn subscribe(&mut self, ranges: Value) -> Value {
        self.request(ranges).await;
        self.dispatch("GUILD_MEMBER_LIST_UPDATE").await
    }

    /// Asserts that no member list update came (everything sent so far handled).
    async fn assert_quiet(&mut self, why: &str) {
        self.sync().await;
        let updates: Vec<&Value> = self
            .seen
            .iter()
            .filter(|(t, _)| t == "GUILD_MEMBER_LIST_UPDATE")
            .map(|(_, d)| d)
            .collect();
        assert!(updates.is_empty(), "{why}: {updates:?}");
    }

    /// The whole list: the first update (for its counts) and every row, in order, asked for
    /// ten pages at a time.
    async fn whole_list(&mut self) -> (Value, Vec<Value>) {
        let first = self.subscribe(pages([0])).await;
        let total: u64 = first["groups"]
            .as_array()
            .unwrap()
            .iter()
            .map(|group| group["count"].as_u64().unwrap() + 1)
            .sum();
        let mut rows: Vec<Option<Value>> = vec![None; usize::try_from(total).unwrap()];
        let mut take = |update: &Value| {
            for op in update["ops"].as_array().unwrap() {
                let start = op["range"][0].as_u64().unwrap();
                for (at, item) in op["items"].as_array().unwrap().iter().enumerate() {
                    let index = usize::try_from(start).unwrap() + at;
                    rows[index] = Some(item.clone());
                }
            }
        };
        take(&first);
        let page_count = total.div_ceil(100);
        let mut page = 0;
        while page < page_count {
            let last = (page + 9).min(page_count - 1);
            let update = self.subscribe(pages(page..=last)).await;
            take(&update);
            page = last + 1;
        }
        let rows = rows
            .into_iter()
            .enumerate()
            .map(|(index, row)| row.unwrap_or_else(|| panic!("row {index} was never sent")))
            .collect();
        (first, rows)
    }
}

/// Nickname, else display name, else username, as the server sorts by.
fn display_name(member: &Value) -> String {
    [
        &member["nick"],
        &member["user"]["global_name"],
        &member["user"]["username"],
    ]
    .into_iter()
    .filter_map(Value::as_str)
    .find(|name| !name.is_empty())
    .unwrap_or_default()
    .to_owned()
}

/// The groups of an update: `(id, count)`.
fn groups(update: &Value) -> Vec<(String, u64)> {
    update["groups"]
        .as_array()
        .unwrap()
        .iter()
        .map(|group| {
            (
                group["id"].as_str().unwrap().to_owned(),
                group["count"].as_u64().unwrap(),
            )
        })
        .collect()
}

/// Checks that `rows` are laid out as `first`'s groups say: each header, then its members
/// sorted by display name without case, then by id. Returns the members by group.
fn check_layout(first: &Value, rows: &[Value]) -> HashMap<String, Vec<Value>> {
    let groups = groups(first);
    let total: u64 = groups.iter().map(|(_, count)| count + 1).sum();
    assert_eq!(rows.len() as u64, total, "the list has Σ (count + 1) rows");
    let mut by_group = HashMap::new();
    let mut at = 0;
    for (id, count) in &groups {
        assert_eq!(
            rows[at]["group"]["id"],
            json!(id),
            "header of {id} at row {at}"
        );
        at += 1;
        let members: Vec<Value> = rows[at..at + usize::try_from(*count).unwrap()]
            .iter()
            .map(|row| row["member"].clone())
            .collect();
        assert!(members.iter().all(|member| member.is_object()));
        let keys: Vec<(String, u64)> = members
            .iter()
            .map(|member| {
                (
                    display_name(member).to_lowercase(),
                    member["user"]["id"].as_str().unwrap().parse().unwrap(),
                )
            })
            .collect();
        assert!(
            keys.windows(2).all(|pair| pair[0] < pair[1]),
            "{id} is sorted by name without case, then id"
        );
        at += members.len();
        by_group.insert(id.clone(), members);
    }
    by_group
}

fn status(member: &Value) -> &str {
    member["presence"]["status"].as_str().unwrap()
}

#[tokio::test]
async fn generated_members_are_listed_as_the_server_lists_them() {
    let server = DevServer::spawn(&fixtures(), "member_list_large");
    let mut client = Client::connect(&server).await;
    let (first, rows) = client.whole_list().await;

    let ids: Vec<String> = groups(&first).into_iter().map(|(id, _)| id).collect();
    assert_eq!(
        ids,
        [STAFF, REGULARS, MODERATORS, "online"],
        "hoist order, then online"
    );
    assert_eq!(first["member_count"], 6000);
    assert_eq!(first["online_count"], 3003);
    let counts: u64 = groups(&first).iter().map(|(_, count)| count).sum();
    assert_eq!(counts, 3003, "the groups count every online member");
    assert!(rows.len() > 3000, "about 3,000 rows: {}", rows.len());

    let by_group = check_layout(&first, &rows);
    // Each member is in the group of its highest hoisted role.
    let hoisted = [STAFF, REGULARS, MODERATORS];
    for (rank, role) in hoisted.iter().enumerate() {
        for member in &by_group[*role] {
            let roles = member["roles"].as_array().unwrap();
            assert!(roles.contains(&json!(role)));
            assert!(
                hoisted[..rank]
                    .iter()
                    .all(|higher| !roles.contains(&json!(higher))),
                "{role} holds no member of a higher role"
            );
        }
    }
    for member in &by_group["online"] {
        let roles = member["roles"].as_array().unwrap();
        assert!(hoisted.iter().all(|role| !roles.contains(&json!(role))));
    }
    // Headers fall deep in the list.
    let online_header = rows
        .iter()
        .position(|row| row["group"]["id"] == "online")
        .unwrap();
    assert!(
        online_header > 1000,
        "\"Online\" starts at row {online_header}"
    );
    // Some custom statuses and games.
    let members: Vec<&Value> = by_group.values().flatten().collect();
    let with_status = members
        .iter()
        .filter(|member| member["presence"]["custom_status"].is_object())
        .count();
    let with_game = members
        .iter()
        .filter(|member| {
            member["presence"]["activities"]
                .as_array()
                .is_some_and(|games| !games.is_empty())
        })
        .count();
    assert!(with_status >= 290, "custom statuses: {with_status}");
    assert!(with_game >= 110, "games: {with_game}");
    // The deep member of the timeline is where the scenario says.
    let deep = rows
        .iter()
        .position(|row| row["member"]["user"]["id"] == DEEP)
        .unwrap();
    assert_eq!(deep, 2684, "member5002's row");
}

#[tokio::test]
async fn the_offline_group_is_hidden_above_the_threshold() {
    let server = DevServer::spawn(&fixtures(), "member_list_large");
    let mut client = Client::connect(&server).await;
    let (first, rows) = client.whole_list().await;
    assert!(groups(&first).iter().all(|(id, _)| id != "offline"));
    assert!(
        rows.iter()
            .filter(|row| row["member"].is_object())
            .all(|row| status(&row["member"]) != "offline"),
        "no offline row"
    );
    assert_eq!(first["member_count"], 6000, "the count is every member");
    assert!(
        rows.last().unwrap()["member"].is_object(),
        "the list ends with a member"
    );
}

#[tokio::test]
async fn listed_at_or_below_it() {
    let server = DevServer::spawn(&fixtures(), "member_list_offline");
    let mut client = Client::connect(&server).await;
    let (first, rows) = client.whole_list().await;
    assert_eq!(first["member_count"], 1500);
    assert_eq!(first["online_count"], 600);
    let groups = groups(&first);
    assert_eq!(groups.last().unwrap(), &("offline".to_owned(), 900));
    let by_group = check_layout(&first, &rows);
    assert!(
        by_group["offline"]
            .iter()
            .all(|member| status(member) == "offline")
    );
    assert!(
        rows.last().unwrap()["member"].is_object(),
        "the list ends with an offline member"
    );
}

#[tokio::test]
async fn a_subset_request_is_answered_with_nothing() {
    let server = DevServer::spawn(&fixtures(), "member_list_large");
    let mut client = Client::connect(&server).await;
    let update = client.subscribe(pages(0..=1)).await;
    assert_eq!(op_ranges(&update), [[0, 99], [100, 199]]);
    client.request(pages([0])).await;
    client.assert_quiet("a subset of the ranges held").await;
    // The subset replaced the ranges: asking for the second page again is an extension.
    let update = client.subscribe(pages(0..=1)).await;
    assert_eq!(op_ranges(&update), [[100, 199]]);
}

#[tokio::test]
async fn equal_ranges_are_answered_with_nothing() {
    let server = DevServer::spawn(&fixtures(), "member_list_large");
    let mut client = Client::connect(&server).await;
    client.subscribe(pages([0, 20])).await;
    client.request(pages([0, 20])).await;
    client.assert_quiet("the ranges held").await;
}

#[tokio::test]
async fn an_extension_is_answered_with_the_difference() {
    let server = DevServer::spawn(&fixtures(), "member_list_large");
    let mut client = Client::connect(&server).await;
    client.subscribe(pages([0])).await;
    let update = client.subscribe(pages([0, 20, 21])).await;
    assert_eq!(op_ranges(&update), [[2000, 2099], [2100, 2199]]);
    assert_eq!(update["ops"][0]["items"].as_array().unwrap().len(), 100);
    // A range overlapping one held is answered with the part not held.
    let update = client
        .subscribe(json!([[0, 99], [2050, 2149], [2150, 2249]]))
        .await;
    assert_eq!(op_ranges(&update), [[2200, 2249]]);
}

#[tokio::test]
async fn an_empty_request_unsubscribes_and_the_next_gets_everything() {
    let server = DevServer::spawn(&fixtures(), "member_list_large");
    let mut client = Client::connect(&server).await;
    client.subscribe(pages(0..=1)).await;
    client.request(json!([])).await;
    client.assert_quiet("an unsubscription").await;
    let update = client.subscribe(pages(0..=1)).await;
    assert_eq!(op_ranges(&update), [[0, 99], [100, 199]]);
}

#[tokio::test]
async fn ranges_are_normalised_as_the_server_does() {
    let server = DevServer::spawn(&fixtures(), "member_list_large");
    let mut client = Client::connect(&server).await;
    // A span of 250 rows, an end past 100,000 and a reversed range are dropped; overlapping
    // ranges are merged and cut into 100s.
    let update = client
        .subscribe(json!([
            [0, 250],
            [99_950, 100_049],
            [150, 50],
            [50, 149],
            [100, 199]
        ]))
        .await;
    assert_eq!(op_ranges(&update), [[50, 149], [150, 199]]);
    assert_eq!(update["ops"][0]["items"].as_array().unwrap().len(), 100);
    assert_eq!(update["ops"][1]["items"].as_array().unwrap().len(), 50);

    // Only the first ten valid ranges count, in the order sent.
    client.request(json!([])).await;
    client.assert_quiet("an unsubscription").await;
    let update = client.subscribe(pages((0..=11).rev())).await;
    let expected: Vec<[u64; 2]> = (2..=11).map(|page| [page * 100, page * 100 + 99]).collect();
    assert_eq!(op_ranges(&update), expected);

    // Nothing valid unsubscribes.
    client.request(json!([[0, 250]])).await;
    client.assert_quiet("nothing valid").await;
    let update = client.subscribe(pages([2])).await;
    assert_eq!(
        op_ranges(&update),
        [[200, 299]],
        "unsubscribed, so all of it"
    );
}

#[tokio::test]
async fn requests_inside_the_window_are_merged() {
    let server = DevServer::spawn(&fixtures(), "member_list_stall");
    let mut client = Client::connect(&server).await;
    let sent = Instant::now();
    let update = client.subscribe(pages([0, 20])).await;
    assert_eq!(
        op_ranges(&update),
        [[0, 99], [2000, 2099]],
        "the leading request at once"
    );
    tokio::time::sleep(Duration::from_millis(50)).await;
    client.request(pages([0, 21])).await;
    let update = client.dispatch("GUILD_MEMBER_LIST_UPDATE").await;
    assert!(
        sent.elapsed() >= WINDOW,
        "answered at the window's end, not at once: {:?}",
        sent.elapsed()
    );
    assert_eq!(op_ranges(&update), [[2100, 2199]], "the union's new part");

    // The server holds the union: a return to the dropped page is a subset.
    client.request(pages([0, 20])).await;
    tokio::time::sleep(WINDOW + Duration::from_millis(100)).await;
    client.assert_quiet("a page the server still holds").await;

    // A page dropped outside a window is asked for again.
    client.request(pages([0])).await;
    tokio::time::sleep(WINDOW + Duration::from_millis(100)).await;
    client.assert_quiet("a subset").await;
    let update = client.subscribe(pages([0, 20])).await;
    assert_eq!(op_ranges(&update), [[2000, 2099]]);

    // Every request is recorded, ranges as received.
    let forked: Snowflake = FORKED.parse().unwrap();
    let general: Snowflake = GENERAL.parse().unwrap();
    let page = |page: u64| MemberListRange(page * 100, page * 100 + 99);
    assert_eq!(
        server.member_list_requests(),
        [
            (forked, general, vec![page(0), page(20)]),
            (forked, general, vec![page(0), page(21)]),
            (forked, general, vec![page(0), page(20)]),
            (forked, general, vec![page(0)]),
            (forked, general, vec![page(0), page(20)]),
        ]
    );
}

#[tokio::test]
async fn a_union_over_ten_ranges_keeps_the_newer_request() {
    let server = DevServer::spawn(&fixtures(), "member_list_stall");
    let mut client = Client::connect(&server).await;
    let update = client.subscribe(pages([0, 2, 4, 6, 8, 10])).await;
    assert_eq!(op_ranges(&update).len(), 6);
    client.request(pages([12, 14, 16, 18, 20, 22])).await;
    let update = client.dispatch("GUILD_MEMBER_LIST_UPDATE").await;
    let newer: Vec<[u64; 2]> = [12, 14, 16, 18, 20, 22]
        .into_iter()
        .map(|page| [page * 100, page * 100 + 99])
        .collect();
    assert_eq!(
        op_ranges(&update),
        newer,
        "twelve ranges: the newer request's"
    );
    // The server holds the newer request only: the older one is asked for again in full.
    let update = client.subscribe(pages([0, 2, 4, 6, 8, 10])).await;
    assert_eq!(op_ranges(&update).len(), 6);
}

#[tokio::test]
async fn a_change_deep_in_the_list_reaches_only_its_subscribers() {
    let server = DevServer::spawn(&fixtures(), "member_list_large");
    let mut deep = Client::connect(&server).await;
    let mut top = Client::connect(&server).await;
    let mut none = Client::connect(&server).await;
    let ranges = pages([0].into_iter().chain(21..=29));
    let first = deep.subscribe(ranges).await;
    let row = |update: &Value| {
        update["ops"]
            .as_array()
            .unwrap()
            .iter()
            .flat_map(|op| op["items"].as_array().unwrap())
            .find(|item| item["member"]["user"]["id"] == DEEP)
            .map(|item| item["member"].clone())
    };
    assert_eq!(status(&row(&first).unwrap()), "online");
    let top_first = top.subscribe(pages([0])).await;
    assert!(row(&top_first).is_none());

    // The timeline turns member5002 dnd two seconds after each READY.
    let update = deep.dispatch("GUILD_MEMBER_LIST_UPDATE").await;
    assert_eq!(
        op_ranges(&update),
        op_ranges(&first),
        "every subscribed range again"
    );
    assert_eq!(status(&row(&update).unwrap()), "dnd");
    let update = top.dispatch("GUILD_MEMBER_LIST_UPDATE").await;
    assert_eq!(op_ranges(&update), [[0, 99]], "only its own range");
    assert!(row(&update).is_none());
    let presence = none.dispatch("PRESENCE_UPDATE").await;
    assert_eq!(presence["user"]["id"], DEEP);
    none.assert_quiet("a session without a member list").await;
}

#[tokio::test]
async fn a_change_to_a_hidden_member_sends_nothing() {
    let server = DevServer::spawn(&fixtures(), "member_list_large");
    let mut client = Client::connect(&server).await;
    client.subscribe(pages([0])).await;
    // Offline and hidden before, invisible and hidden after: the list is unchanged.
    let gateway = server.gateway();
    gateway.set_member_status(Snowflake(HIDDEN), UserStatus::Invisible);
    client.assert_quiet("a hidden member stays hidden").await;
    // Online, the member is listed: the list changed.
    gateway.set_member_status(Snowflake(HIDDEN), UserStatus::Online);
    let update = client.dispatch("GUILD_MEMBER_LIST_UPDATE").await;
    assert_eq!(update["online_count"], 3004);
}

#[tokio::test]
async fn existing_scenarios_are_unchanged() {
    // Snapshots of the first answer taken before the server's rules changed (#195).
    for (scenario, ranges) in [("activity", pages([0])), ("cosmetics_large", pages([0, 9]))] {
        let server = DevServer::spawn(&fixtures(), scenario);
        let mut client = Client::connect(&server).await;
        let update = client.subscribe(ranges).await;
        let path = fixtures().join(format!("member_list/snapshots/{scenario}.json"));
        let snapshot: Value =
            serde_json::from_str(&std::fs::read_to_string(&path).unwrap()).unwrap();
        assert_eq!(update, snapshot, "{scenario}'s first answer changed");
    }
}
