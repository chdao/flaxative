//! Two worlds, per-token sessions and a second login (multi-instance plan, Task 2; spec §12):
//! the first world on `127.0.0.1`, the second on `localhost`, each with its own discovery
//! document, users and tokens; the persona `demo2` beside `demo` on the first world; the
//! request log that says which token reached which world. Driven with plain `reqwest` and the
//! real gateway client. Nothing leaves the loopback interface.

use std::collections::BTreeMap;
use std::path::PathBuf;
use std::sync::{Arc, Mutex};
use std::time::Duration;

use fluxer_devserver::{
    AuthSeen, DEMO_LOGIN, DEMO_PASSWORD, DevServer, DevWorlds, OTHER_LOGIN, SECOND_LOGIN,
    SeenRequest,
};
use fluxer_gateway::{
    Compression, Connection, ConnectionEvent, FrameDirection, GatewayMachine, GatewayState,
};
use fluxer_proto::Envelope;
use fluxer_proto::UserStatus;
use fluxer_proto::gateway::{ClientProperties, PresenceUpdate};
use reqwest::header::AUTHORIZATION;
use secrecy::SecretString;
use serde_json::{Value, json};
use sha2::{Digest, Sha256};
use url::Url;

const STEP: Duration = Duration::from_secs(20);
/// "Forked" on the first world, "Elsewhere" on the second.
const GUILD: &str = "1554245914976059392";
/// `#general` of "Forked" on the first world, `#lobby` of "Elsewhere" on the second.
const GENERAL: &str = "1554245923565993984";
/// `demo` ("charlie"), `demo2` ("dora") and `other` ("otto").
const DEMO_ID: &str = "1554240000000000001";
const DEMO2_ID: &str = "1554240000000000004";
const OTHER_ID: &str = "1554290000000000001";
/// Every scenario of `fixtures/scenarios` before this task; their `READY` and login answers
/// are recorded in [`EXISTING_ANSWERS`].
const EXISTING_ANSWERS: &str = "worlds/existing_answers.json";

fn fixtures() -> PathBuf {
    PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../../fixtures")
}

fn http() -> reqwest::Client {
    reqwest::Client::builder()
        .redirect(reqwest::redirect::Policy::none())
        .build()
        .unwrap()
}

fn api(world: &Url, path: &str) -> Url {
    world.join(&format!("api/v1/{path}")).unwrap()
}

/// `POST /auth/login`: the status and the body.
async fn login_raw(world: &Url, login: &str) -> (u16, Value) {
    let response = http()
        .post(api(world, "auth/login"))
        .json(&json!({"login": login, "password": DEMO_PASSWORD}))
        .send()
        .await
        .unwrap();
    let status = response.status().as_u16();
    (status, response.json().await.unwrap_or(Value::Null))
}

/// `GET /api/.well-known/fluxer`.
async fn discovery(world: &Url) -> Value {
    http()
        .get(world.join("api/.well-known/fluxer").unwrap())
        .send()
        .await
        .unwrap()
        .json()
        .await
        .unwrap()
}

/// What an `IDENTIFY` with `token` gets: the raw `d` of `READY`, or the state the connection
/// ended in (`AuthFailed` for a refused token).
async fn ready_of(world: &Url, token: &str) -> Result<Value, GatewayState> {
    let gateway = discovery(world).await["endpoints"]["gateway"]
        .as_str()
        .map(|url| Url::parse(url).unwrap())
        .unwrap();
    let seen: Arc<Mutex<Option<Value>>> = Arc::default();
    let tap = {
        let seen = Arc::clone(&seen);
        Arc::new(
            move |direction: FrameDirection, frame: &fluxer_proto::Envelope| {
                if direction == FrameDirection::Received && frame.t.as_deref() == Some("READY") {
                    *seen.lock().unwrap() = frame.d.clone();
                }
            },
        )
    };
    let machine = GatewayMachine::new(SecretString::from(token), ClientProperties::default())
        .with_seed(13)
        .with_compression(Compression::None);
    let mut connection = Connection::connect_with_tap(gateway, machine, Some(tap))
        .await
        .unwrap();
    let outcome = loop {
        let event = tokio::time::timeout(STEP, connection.next())
            .await
            .expect("no gateway event in time")
            .expect("the connection stopped");
        match event {
            ConnectionEvent::Dispatch(_, fluxer_proto::GatewayEvent::Ready(_)) => {
                break Ok(seen.lock().unwrap().take().expect("the raw READY"));
            }
            ConnectionEvent::State(state @ GatewayState::AuthFailed) => break Err(state),
            _ => {}
        }
    };
    connection.close().await;
    outcome
}

fn digest(value: &Value) -> String {
    let text = serde_json::to_string(value).unwrap();
    Sha256::digest(text.as_bytes())
        .iter()
        .map(|byte| format!("{byte:02x}"))
        .collect()
}

/// `READY` without what differs from run to run: the timed mutes of `[dailyuse]` end a fixed
/// time after the server started (every `end_time`).
fn stable_ready(mut ready: Value) -> Value {
    fn walk(value: &mut Value) {
        match value {
            Value::Object(fields) => {
                for (key, value) in fields.iter_mut() {
                    if key == "end_time" && value.is_string() {
                        *value = json!("<timed>");
                    } else {
                        walk(value);
                    }
                }
            }
            Value::Array(items) => items.iter_mut().for_each(walk),
            _ => {}
        }
    }
    walk(&mut ready);
    ready
}

/// The scenarios this task found (the new `multi*` ones are not "existing").
fn existing_scenarios() -> Vec<String> {
    let mut names: Vec<String> = std::fs::read_dir(fixtures().join("scenarios"))
        .unwrap()
        .filter_map(|entry| {
            let name = entry.ok()?.file_name().into_string().ok()?;
            let name = name.strip_suffix(".toml")?.to_owned();
            (!name.starts_with("multi")).then_some(name)
        })
        .collect();
    names.sort();
    names
}

/// Every existing scenario answers the demo login and `READY` exactly as before this task:
/// digests recorded on the base commit (`FLUXER_RECORD_EXISTING_ANSWERS=1` records them again,
/// which only a task allowed to change the answers may do).
#[tokio::test(flavor = "multi_thread")]
async fn existing_scenarios_unchanged() {
    let mut answers = BTreeMap::new();
    for scenario in existing_scenarios() {
        let server = DevServer::spawn(&fixtures(), &scenario);
        let (status, login) = login_raw(&server.instance_url, DEMO_LOGIN).await;
        assert_eq!(status, 200, "{scenario}");
        let token = login["token"].as_str().unwrap().to_owned();
        let ready = ready_of(&server.instance_url, &token)
            .await
            .unwrap_or_else(|state| panic!("{scenario}: {state:?}"));
        // Each login makes a session of its own, with a new token (#1547): the rest of the
        // answer is compared.
        let mut login = login;
        login["token"] = json!("<a new session's token>");
        answers.insert(
            scenario,
            json!({"login": digest(&login), "ready": digest(&stable_ready(ready))}),
        );
    }
    let path = fixtures().join(EXISTING_ANSWERS);
    if std::env::var_os("FLUXER_RECORD_EXISTING_ANSWERS").is_some() {
        std::fs::create_dir_all(path.parent().unwrap()).unwrap();
        let text = serde_json::to_string_pretty(&answers).unwrap();
        std::fs::write(&path, format!("{text}\n")).unwrap();
        return;
    }
    let recorded: BTreeMap<String, Value> =
        serde_json::from_str(&std::fs::read_to_string(&path).unwrap()).unwrap();
    let changed: Vec<&String> = recorded
        .iter()
        .filter(|(name, recorded)| answers.get(*name) != Some(*recorded))
        .map(|(name, _)| name)
        .collect();
    // A recorded scenario that is gone counts as changed.
    assert!(changed.is_empty(), "answers changed for {changed:?}");
}

fn spawn() -> DevWorlds {
    DevWorlds::spawn(&fixtures(), "multi")
}

/// Signs in as `login`: its token.
async fn token_of(world: &Url, login: &str) -> String {
    let (status, answer) = login_raw(world, login).await;
    assert_eq!(status, 200, "{login}: {answer}");
    answer["token"].as_str().unwrap().to_owned()
}

/// `GET` (or `POST` with `body`) of `path` under the API with `token`: the status and body.
async fn call(world: &Url, path: &str, token: Option<&str>, body: Option<Value>) -> (u16, Value) {
    let client = http();
    let mut request = match &body {
        Some(body) => client.post(api(world, path)).json(body),
        None => client.get(api(world, path)),
    };
    if let Some(token) = token {
        request = request.header(AUTHORIZATION, token);
    }
    let response = request.send().await.unwrap();
    let status = response.status().as_u16();
    (status, response.json().await.unwrap_or(Value::Null))
}

fn guild_name(ready: &Value, guild: &str) -> Option<String> {
    ready["guilds"]
        .as_array()?
        .iter()
        .find(|known| known["id"] == json!(guild))
        .and_then(|known| known["properties"]["name"].as_str())
        .map(str::to_owned)
}

fn channel_name(ready: &Value, channel: &str) -> Option<String> {
    ready["guilds"]
        .as_array()?
        .iter()
        .flat_map(|guild| guild["channels"].as_array().into_iter().flatten())
        .find(|known| known["id"] == json!(channel))
        .and_then(|known| known["name"].as_str())
        .map(str::to_owned)
}

#[tokio::test(flavor = "multi_thread")]
async fn two_worlds_have_different_origins() {
    let worlds = spawn();
    let (first, second) = (&worlds.first.instance_url, &worlds.second.instance_url);
    assert_eq!(first.host_str(), Some("127.0.0.1"));
    assert_eq!(second.host_str(), Some("localhost"));
    assert_ne!(first.port(), second.port());
    assert_ne!(first.origin(), second.origin());
    // `localhost` answers like any instance.
    assert!(discovery(second).await["endpoints"]["api"].is_string());
}

#[tokio::test(flavor = "multi_thread")]
async fn each_discovery_points_at_its_own_world() {
    let worlds = spawn();
    for world in [&worlds.first.instance_url, &worlds.second.instance_url] {
        let endpoints = discovery(world).await["endpoints"].clone();
        let endpoints = endpoints.as_object().expect("endpoints");
        assert!(!endpoints.is_empty());
        for (name, endpoint) in endpoints {
            let Some(endpoint) = endpoint.as_str() else {
                continue;
            };
            let mut url = Url::parse(endpoint).unwrap();
            // The gateway's origin is the world's with `ws` for `http`.
            if url.scheme() == "ws" {
                url.set_scheme("http").unwrap();
            }
            assert_eq!(
                url.origin(),
                world.origin(),
                "{name}: {endpoint} of {world}"
            );
        }
    }
}

#[tokio::test(flavor = "multi_thread")]
async fn logins_give_distinct_tokens_and_users() {
    let worlds = spawn();
    let (first, second) = (&worlds.first.instance_url, &worlds.second.instance_url);
    let mut tokens = Vec::new();
    for (world, login, user) in [
        (first, DEMO_LOGIN, DEMO_ID),
        (first, SECOND_LOGIN, DEMO2_ID),
        (second, OTHER_LOGIN, OTHER_ID),
    ] {
        let (status, answer) = login_raw(world, login).await;
        assert_eq!(status, 200, "{login}");
        assert_eq!(answer["user_id"], json!(user), "{login}");
        assert_eq!(answer["user"]["id"], json!(user), "{login}");
        let token = answer["token"].as_str().unwrap().to_owned();
        // `/users/@me` agrees with the login.
        let (status, me) = call(world, "users/@me", Some(&token), None).await;
        assert_eq!((status, me["id"].clone()), (200, json!(user)), "{login}");
        tokens.push(token);
    }
    tokens.sort();
    tokens.dedup();
    assert_eq!(tokens.len(), 3, "three distinct tokens");
    // Each login belongs to its world only.
    assert_eq!(login_raw(first, OTHER_LOGIN).await.0, 400);
    assert_eq!(login_raw(second, DEMO_LOGIN).await.0, 400);
    assert_eq!(login_raw(second, SECOND_LOGIN).await.0, 400);
}

#[tokio::test(flavor = "multi_thread")]
async fn token_of_one_world_is_refused_by_the_other() {
    let worlds = spawn();
    let (first, second) = (&worlds.first.instance_url, &worlds.second.instance_url);
    let demo = token_of(first, DEMO_LOGIN).await;
    let other = token_of(second, OTHER_LOGIN).await;
    assert_eq!(call(first, "users/@me", Some(&other), None).await.0, 401);
    assert_eq!(call(second, "users/@me", Some(&demo), None).await.0, 401);
    assert_eq!(
        ready_of(first, &other).await.err(),
        Some(GatewayState::AuthFailed)
    );
    assert_eq!(
        ready_of(second, &demo).await.err(),
        Some(GatewayState::AuthFailed)
    );
    // Each is still good at home.
    assert!(ready_of(first, &demo).await.is_ok());
    assert!(ready_of(second, &other).await.is_ok());
}

#[tokio::test(flavor = "multi_thread")]
async fn request_log_marks_foreign_tokens() {
    let worlds = spawn();
    let (first, second) = (&worlds.first.instance_url, &worlds.second.instance_url);
    let demo = token_of(first, DEMO_LOGIN).await;
    let demo2 = token_of(first, SECOND_LOGIN).await;
    let other = token_of(second, OTHER_LOGIN).await;
    let log = worlds.first.request_log();
    log.clear();
    call(first, "users/@me", Some(&demo), None).await;
    call(first, "users/@me", Some(&demo2), None).await;
    call(first, "users/@me", Some(&other), None).await;
    call(
        first,
        "users/@me",
        Some("flx_FIXTUREmadeUpNobodysToken"),
        None,
    )
    .await;
    discovery(first).await;
    let _ = ready_of(first, &other).await;
    let _ = ready_of(first, &demo).await;
    let entries = log.entries();
    let at = |path: &str, auth: AuthSeen| SeenRequest {
        path: path.to_owned(),
        method: if path == "/gateway" { "WS" } else { "GET" }.to_owned(),
        multipart: false,
        auth,
        body: None,
    };
    let me = "/api/v1/users/@me";
    let discovery = "/api/.well-known/fluxer";
    let own = |id: &str| AuthSeen::Own(id.parse().unwrap());
    // Each `ready_of` asks the discovery document for the gateway first.
    assert_eq!(
        entries,
        vec![
            at(me, own(DEMO_ID)),
            at(me, own(DEMO2_ID)),
            at(me, AuthSeen::Foreign),
            at(me, AuthSeen::Unknown),
            at(discovery, AuthSeen::None),
            at(discovery, AuthSeen::None),
            at("/gateway", AuthSeen::Foreign),
            at(discovery, AuthSeen::None),
            at("/gateway", own(DEMO_ID)),
        ]
    );
    // The other world saw none of it, and the log keeps no token.
    assert!(
        worlds
            .second
            .request_log()
            .entries()
            .iter()
            .all(|entry| entry.auth != AuthSeen::Foreign)
    );
    let shown = format!("{entries:?}");
    for token in [&demo, &demo2, &other] {
        assert!(!shown.contains(token.as_str()), "{shown}");
    }
}

#[tokio::test(flavor = "multi_thread")]
async fn ready_is_per_persona() {
    let worlds = spawn();
    let first = &worlds.first.instance_url;
    let demo = ready_of(first, &token_of(first, DEMO_LOGIN).await)
        .await
        .unwrap();
    let demo2 = ready_of(first, &token_of(first, SECOND_LOGIN).await)
        .await
        .unwrap();
    assert_eq!(demo["user"]["id"], json!(DEMO_ID));
    assert_eq!(demo2["user"]["id"], json!(DEMO2_ID));
    // Both are in "Forked".
    assert_eq!(guild_name(&demo, GUILD).as_deref(), Some("Forked"));
    assert_eq!(guild_name(&demo2, GUILD).as_deref(), Some("Forked"));
    // demo2 has a DM with demo; demo's DMs are those of `basic`.
    let recipients = |ready: &Value| -> Vec<String> {
        ready["private_channels"]
            .as_array()
            .into_iter()
            .flatten()
            .flat_map(|dm| dm["recipients"].as_array().into_iter().flatten())
            .filter_map(|user| user["id"].as_str().map(str::to_owned))
            .collect()
    };
    assert_eq!(recipients(&demo2), vec![DEMO_ID.to_owned()]);
    assert!(!recipients(&demo).contains(&DEMO2_ID.to_owned()));
    // Settings are the persona's own: demo2's theme is light, demo's dark.
    assert_eq!(demo["user_settings"]["theme"], json!("dark"));
    assert_eq!(demo2["user_settings"]["theme"], json!("light"));
    let token2 = token_of(first, SECOND_LOGIN).await;
    let (_, settings) = call(first, "users/@me/settings", Some(&token2), None).await;
    assert_eq!(settings["theme"], json!("light"));
    // The DM opens as demo2's own.
    let (status, dm) = call(
        first,
        "users/@me/channels",
        Some(&token2),
        Some(json!({"recipient_id": DEMO_ID})),
    )
    .await;
    assert_eq!(status, 200);
    assert_eq!(dm["recipients"][0]["id"], json!(DEMO_ID));
}

#[tokio::test(flavor = "multi_thread")]
async fn message_sent_by_demo2_reaches_demo_on_the_gateway() {
    let worlds = spawn();
    let first = &worlds.first.instance_url;
    let demo = token_of(first, DEMO_LOGIN).await;
    let demo2 = token_of(first, SECOND_LOGIN).await;
    let gateway = discovery(first).await["endpoints"]["gateway"]
        .as_str()
        .map(|url| Url::parse(url).unwrap())
        .unwrap();
    let machine = GatewayMachine::new(SecretString::from(demo), ClientProperties::default())
        .with_seed(13)
        .with_compression(Compression::None);
    let mut connection = Connection::connect(gateway, machine).await.unwrap();
    // READY first, so the session is subscribed.
    loop {
        let event = tokio::time::timeout(STEP, connection.next())
            .await
            .unwrap()
            .unwrap();
        if matches!(
            event,
            ConnectionEvent::Dispatch(_, fluxer_proto::GatewayEvent::Ready(_))
        ) {
            break;
        }
    }
    let content = "Hello from dora on the same instance";
    let (status, sent) = call(
        first,
        &format!("channels/{GENERAL}/messages"),
        Some(&demo2),
        Some(json!({"content": content})),
    )
    .await;
    assert_eq!(status, 200, "{sent}");
    assert_eq!(sent["author"]["id"], json!(DEMO2_ID));
    let message = loop {
        let event = tokio::time::timeout(STEP, connection.next())
            .await
            .expect("the message in time")
            .unwrap();
        if let ConnectionEvent::Dispatch(_, fluxer_proto::GatewayEvent::MessageCreate(message)) =
            event
            && message.content == content
        {
            break message;
        }
    };
    assert_eq!(message.author.id.to_string(), DEMO2_ID);
    connection.close().await;
    // And the history has it, as demo2 sent it.
    let (_, page) = call(
        first,
        &format!("channels/{GENERAL}/messages?limit=1"),
        Some(&demo2),
        None,
    )
    .await;
    assert_eq!(page[0]["author"]["id"], json!(DEMO2_ID));
}

#[tokio::test(flavor = "multi_thread")]
async fn logout_ends_only_that_session() {
    let worlds = spawn();
    let first = &worlds.first.instance_url;
    let demo = token_of(first, DEMO_LOGIN).await;
    let demo2 = token_of(first, SECOND_LOGIN).await;
    let response = http()
        .post(api(first, "auth/logout"))
        .header(AUTHORIZATION, &demo2)
        .send()
        .await
        .unwrap();
    assert_eq!(response.status().as_u16(), 204);
    assert_eq!(call(first, "users/@me", Some(&demo2), None).await.0, 401);
    assert_eq!(
        ready_of(first, &demo2).await.err(),
        Some(GatewayState::AuthFailed)
    );
    // demo goes on.
    assert_eq!(call(first, "users/@me", Some(&demo), None).await.0, 200);
    assert!(ready_of(first, &demo).await.is_ok());
    // Signing in again is a new session.
    let again = token_of(first, SECOND_LOGIN).await;
    assert_ne!(again, demo2);
    let (status, me) = call(first, "users/@me", Some(&again), None).await;
    assert_eq!((status, me["id"].clone()), (200, json!(DEMO2_ID)));
}

/// Connects to `world`'s gateway with `token` and returns once `READY` came.
async fn connected(world: &Url, token: &str) -> Connection {
    let gateway = discovery(world).await["endpoints"]["gateway"]
        .as_str()
        .map(|url| Url::parse(url).unwrap())
        .unwrap();
    let machine = GatewayMachine::new(SecretString::from(token), ClientProperties::default())
        .with_seed(13)
        .with_compression(Compression::None);
    let mut connection = Connection::connect(gateway, machine).await.unwrap();
    loop {
        let event = tokio::time::timeout(STEP, connection.next())
            .await
            .expect("READY in time")
            .unwrap();
        if matches!(
            event,
            ConnectionEvent::Dispatch(_, fluxer_proto::GatewayEvent::Ready(_))
        ) {
            return connection;
        }
    }
}

/// The next `PRESENCE_UPDATE` of `user` that `connection` gets.
async fn presence_of(connection: &mut Connection, user: &str) -> fluxer_proto::Presence {
    loop {
        let event = tokio::time::timeout(STEP, connection.next())
            .await
            .expect("the presence in time")
            .unwrap();
        if let ConnectionEvent::Dispatch(_, fluxer_proto::GatewayEvent::PresenceUpdate(presence)) =
            event
            && presence.user.id().to_string() == user
        {
            return *presence;
        }
    }
}

fn status(status: UserStatus) -> Envelope {
    Envelope::presence_update(&PresenceUpdate {
        status,
        afk: false,
        mobile: false,
        custom_status: None,
        activities: None,
    })
}

/// One persona's presence reaches the sessions of the other personas of its guild, both
/// ways, as the real gateway sends a member's presence to the guild (#1512).
#[tokio::test(flavor = "multi_thread")]
async fn a_persona_sees_another_personas_presence() {
    let worlds = spawn();
    let first = &worlds.first.instance_url;
    let mut demo = connected(first, &token_of(first, DEMO_LOGIN).await).await;
    let mut demo2 = connected(first, &token_of(first, SECOND_LOGIN).await).await;

    demo.send(status(UserStatus::Dnd));
    let seen = presence_of(&mut demo2, DEMO_ID).await;
    assert_eq!(seen.status, UserStatus::Dnd);
    assert_eq!(
        seen.guild_id.map(|id| id.to_string()).as_deref(),
        Some(GUILD)
    );

    demo2.send(status(UserStatus::Idle));
    let seen = presence_of(&mut demo, DEMO2_ID).await;
    assert_eq!(seen.status, UserStatus::Idle);
    // Invisible shows as offline.
    demo2.send(status(UserStatus::Invisible));
    assert_eq!(
        presence_of(&mut demo, DEMO2_ID).await.status,
        UserStatus::Offline
    );
    // demo2's presence is its own: the first persona's watcher never got it.
    assert!(
        worlds
            .first
            .presence()
            .published()
            .iter()
            .all(|published| published["user"]["id"] == json!(DEMO_ID))
    );
    demo.close().await;
    demo2.close().await;
}

/// Each password login is a session of its own, as on the server: a late logout of the
/// earlier one leaves the later one signed in (#1547).
#[tokio::test(flavor = "multi_thread")]
async fn each_password_login_is_a_new_session() {
    let worlds = spawn();
    let first = &worlds.first.instance_url;
    let earlier = token_of(first, DEMO_LOGIN).await;
    let later = token_of(first, DEMO_LOGIN).await;
    assert_ne!(earlier, later);
    let response = http()
        .post(api(first, "auth/logout"))
        .header(AUTHORIZATION, &earlier)
        .send()
        .await
        .unwrap();
    assert_eq!(response.status().as_u16(), 204);
    assert_eq!(call(first, "users/@me", Some(&earlier), None).await.0, 401);
    let (status, me) = call(first, "users/@me", Some(&later), None).await;
    assert_eq!((status, me["id"].clone()), (200, json!(DEMO_ID)));
}

#[tokio::test(flavor = "multi_thread")]
async fn second_world_reuses_first_guild_id_under_another_name() {
    let worlds = spawn();
    let (first, second) = (&worlds.first.instance_url, &worlds.second.instance_url);
    let here = ready_of(first, &token_of(first, DEMO_LOGIN).await)
        .await
        .unwrap();
    let other = token_of(second, OTHER_LOGIN).await;
    let there = ready_of(second, &other).await.unwrap();
    assert_eq!(there["user"]["id"], json!(OTHER_ID));
    assert_eq!(guild_name(&here, GUILD).as_deref(), Some("Forked"));
    assert_eq!(guild_name(&there, GUILD).as_deref(), Some("Elsewhere"));
    assert_eq!(channel_name(&here, GENERAL).as_deref(), Some("general"));
    assert_eq!(channel_name(&there, GENERAL).as_deref(), Some("lobby"));
    // The same channel id has the second world's own history there.
    let (status, page) = call(
        second,
        &format!("channels/{GENERAL}/messages"),
        Some(&other),
        None,
    )
    .await;
    assert_eq!(status, 200);
    let page = page.as_array().unwrap();
    assert_eq!(page.len(), 3);
    assert!(
        page.iter()
            .all(|message| message["channel_id"] == json!(GENERAL)
                && message["author"]["id"] != json!(DEMO_ID))
    );
    // One DM, with zed.
    assert_eq!(there["private_channels"].as_array().map(Vec::len), Some(1));
}

// ---- Review fixes (PR #1334): DMs, private dispatches and session ends per persona ----------

/// `demo`'s DM with "bob" in `basic`.
const DEMO_BOB_DM: &str = "1554246065299914752";
/// "bob", whom `demo` has a DM with and `demo2` has none.
const BOB_ID: &str = "1554240000000000002";
/// The DM of `demo2` and `demo` (`rest/ready_demo2.json`).
const DEMO_DEMO2_DM: &str = "1554246065299914760";

/// `PATCH` of `path` under the API with `token`: the status and body.
async fn patch(world: &Url, path: &str, token: &str, body: Value) -> (u16, Value) {
    let response = http()
        .patch(api(world, path))
        .header(AUTHORIZATION, token)
        .json(&body)
        .send()
        .await
        .unwrap();
    let status = response.status().as_u16();
    (status, response.json().await.unwrap_or(Value::Null))
}

/// A gateway session of `token` that keeps every dispatch it receives, past its `READY`.
struct Watch {
    connection: Connection,
    seen: Arc<Mutex<Vec<(String, Value)>>>,
}

impl Watch {
    async fn start(world: &Url, token: &str) -> Watch {
        let gateway = discovery(world).await["endpoints"]["gateway"]
            .as_str()
            .map(|url| Url::parse(url).unwrap())
            .unwrap();
        let seen: Arc<Mutex<Vec<(String, Value)>>> = Arc::default();
        let tap = {
            let seen = Arc::clone(&seen);
            Arc::new(
                move |direction: FrameDirection, frame: &fluxer_proto::Envelope| {
                    if direction == FrameDirection::Received
                        && let Some(t) = &frame.t
                    {
                        seen.lock()
                            .unwrap()
                            .push((t.clone(), frame.d.clone().unwrap_or(Value::Null)));
                    }
                },
            )
        };
        let machine = GatewayMachine::new(SecretString::from(token), ClientProperties::default())
            .with_seed(13)
            .with_compression(Compression::None);
        let connection = Connection::connect_with_tap(gateway, machine, Some(tap))
            .await
            .unwrap();
        let mut watch = Watch { connection, seen };
        watch.until("READY", |_| true).await;
        watch
    }

    /// Drives the connection until a dispatch `t` that `wanted` accepts arrives: its `d`.
    async fn until(&mut self, t: &str, wanted: impl Fn(&Value) -> bool) -> Value {
        let deadline = tokio::time::Instant::now() + STEP;
        loop {
            let found = self
                .seen
                .lock()
                .unwrap()
                .iter()
                .find(|(seen, d)| seen == t && wanted(d))
                .map(|(_, d)| d.clone());
            if let Some(d) = found {
                return d;
            }
            tokio::time::timeout_at(deadline, self.connection.next())
                .await
                .unwrap_or_else(|_| panic!("no {t} in time"))
                .expect("the connection stopped");
        }
    }

    /// Every dispatch `t` received so far.
    fn all(&self, t: &str) -> Vec<Value> {
        self.seen
            .lock()
            .unwrap()
            .iter()
            .filter(|(seen, _)| seen == t)
            .map(|(_, d)| d.clone())
            .collect()
    }
}

#[tokio::test(flavor = "multi_thread")]
async fn demo2_opens_its_own_dm_with_a_user_of_demo() {
    let worlds = spawn();
    let first = &worlds.first.instance_url;
    let demo = token_of(first, DEMO_LOGIN).await;
    let demo2 = token_of(first, SECOND_LOGIN).await;
    let mut watch2 = Watch::start(first, &demo2).await;
    let mut watch = Watch::start(first, &demo).await;
    let open = json!({"recipient_id": BOB_ID});
    let (status, dm) = call(
        first,
        "users/@me/channels",
        Some(&demo2),
        Some(open.clone()),
    )
    .await;
    assert_eq!(status, 200, "{dm}");
    let id = dm["id"].as_str().unwrap().to_owned();
    // Not demo's DM with bob: a DM of demo2's own.
    assert_ne!(id, DEMO_BOB_DM);
    assert_eq!(dm["recipients"][0]["id"], json!(BOB_ID));
    // Opening it again gives the same one.
    let (_, again) = call(first, "users/@me/channels", Some(&demo2), Some(open)).await;
    assert_eq!(again["id"], json!(id));
    // demo2 reads and writes it.
    let messages = format!("channels/{id}/messages");
    assert_eq!(call(first, &messages, Some(&demo2), None).await.0, 200);
    let content = "Hello bob, from dora";
    let (status, sent) = call(
        first,
        &messages,
        Some(&demo2),
        Some(json!({"content": content})),
    )
    .await;
    assert_eq!(status, 200, "{sent}");
    // Its CHANNEL_CREATE and the message reach demo2 only.
    watch2
        .until("CHANNEL_CREATE", |d| d["id"] == json!(id))
        .await;
    watch2
        .until("MESSAGE_CREATE", |d| d["content"] == json!(content))
        .await;
    // demo's own DM with bob is not demo2's, and demo2's DM is not demo's.
    let bob = format!("channels/{DEMO_BOB_DM}/messages");
    assert_eq!(call(first, &bob, Some(&demo2), None).await.0, 404);
    assert_eq!(call(first, &messages, Some(&demo), None).await.0, 404);
    // demo's session, which saw everything up to a later message of its own, saw neither.
    let (status, _) = call(
        first,
        &format!("channels/{GENERAL}/messages"),
        Some(&demo),
        Some(json!({"content": "marker"})),
    )
    .await;
    assert_eq!(status, 200);
    watch
        .until("MESSAGE_CREATE", |d| d["content"] == json!("marker"))
        .await;
    assert!(
        watch
            .all("CHANNEL_CREATE")
            .iter()
            .all(|d| d["id"] != json!(id))
    );
    assert!(
        watch
            .all("MESSAGE_CREATE")
            .iter()
            .all(|d| d["content"] != json!(content))
    );
    watch.connection.close().await;
    watch2.connection.close().await;
}

#[tokio::test(flavor = "multi_thread")]
async fn demo_and_demo2_share_one_dm() {
    let worlds = spawn();
    let first = &worlds.first.instance_url;
    let demo = token_of(first, DEMO_LOGIN).await;
    let demo2 = token_of(first, SECOND_LOGIN).await;
    let mut watch2 = Watch::start(first, &demo2).await;
    let (status, dm) = call(
        first,
        "users/@me/channels",
        Some(&demo),
        Some(json!({"recipient_id": DEMO2_ID})),
    )
    .await;
    assert_eq!(status, 200, "{dm}");
    assert_eq!(dm["id"], json!(DEMO_DEMO2_DM));
    assert_eq!(dm["recipients"][0]["id"], json!(DEMO2_ID));
    let content = "Hello dora, from charlie";
    let (status, sent) = call(
        first,
        &format!("channels/{DEMO_DEMO2_DM}/messages"),
        Some(&demo),
        Some(json!({"content": content})),
    )
    .await;
    assert_eq!(status, 200, "{sent}");
    let message = watch2
        .until("MESSAGE_CREATE", |d| d["content"] == json!(content))
        .await;
    assert_eq!(message["author"]["id"], json!(DEMO_ID));
    let (_, page) = call(
        first,
        &format!("channels/{DEMO_DEMO2_DM}/messages?limit=1"),
        Some(&demo2),
        None,
    )
    .await;
    assert_eq!(page[0]["content"], json!(content));
    watch2.connection.close().await;
}

#[tokio::test(flavor = "multi_thread")]
async fn private_dispatches_reach_only_their_account() {
    let worlds = spawn();
    let first = &worlds.first.instance_url;
    let demo = token_of(first, DEMO_LOGIN).await;
    let demo2 = token_of(first, SECOND_LOGIN).await;
    let mut watch = Watch::start(first, &demo).await;
    let mut watch2 = Watch::start(first, &demo2).await;
    // demo's settings change, then demo2's.
    let (status, _) = patch(
        first,
        "users/@me/settings",
        &demo,
        json!({"theme": "light", "locale": "fr"}),
    )
    .await;
    assert_eq!(status, 200);
    let (status, settings2) = patch(
        first,
        "users/@me/settings",
        &demo2,
        json!({"theme": "dark"}),
    )
    .await;
    assert_eq!(status, 200);
    assert_eq!(settings2["theme"], json!("dark"));
    // demo2 hears of its own change only; demo of its own only.
    watch2.until("USER_SETTINGS_UPDATE", |_| true).await;
    watch
        .until("USER_SETTINGS_UPDATE", |d| d["locale"] == json!("fr"))
        .await;
    let ack = json!({"read_states": [{"channel_id": GENERAL, "message_id": GENERAL}]});
    let (status, _) = call(first, "read-states/ack", Some(&demo2), Some(ack.clone())).await;
    assert_eq!(status, 200);
    watch2.until("MESSAGE_ACK", |_| true).await;
    let (status, _) = call(first, "read-states/ack", Some(&demo), Some(ack)).await;
    assert_eq!(status, 200);
    watch.until("MESSAGE_ACK", |_| true).await;
    // A last dispatch both see, so that both have received everything before it.
    let (status, _) = call(
        first,
        &format!("channels/{GENERAL}/messages"),
        Some(&demo),
        Some(json!({"content": "marker"})),
    )
    .await;
    assert_eq!(status, 200);
    for watch in [&mut watch, &mut watch2] {
        watch
            .until("MESSAGE_CREATE", |d| d["content"] == json!("marker"))
            .await;
    }
    let settings: Vec<Value> = watch2.all("USER_SETTINGS_UPDATE");
    assert_eq!(settings.len(), 1, "{settings:?}");
    assert_eq!(settings[0]["theme"], json!("dark"));
    assert_ne!(settings[0]["locale"], json!("fr"));
    assert_eq!(watch2.all("MESSAGE_ACK").len(), 1);
    assert_eq!(watch.all("USER_SETTINGS_UPDATE").len(), 1);
    assert_eq!(watch.all("MESSAGE_ACK").len(), 1);
    watch.connection.close().await;
    watch2.connection.close().await;
}

#[tokio::test(flavor = "multi_thread")]
async fn ending_demos_sessions_keeps_demo2_connected() {
    let worlds = spawn();
    let first = &worlds.first.instance_url;
    let demo = token_of(first, DEMO_LOGIN).await;
    let demo2 = token_of(first, SECOND_LOGIN).await;
    let mut watch2 = Watch::start(first, &demo2).await;
    let identifies = worlds.first.gateway().identifies();
    let resumes = worlds.first.gateway().resumes();
    // demo changes its password: every session of demo ends.
    let (status, changed) = call(
        first,
        "users/@me/password",
        Some(&demo),
        Some(json!({"new_password": "a new passphrase", "password": DEMO_PASSWORD})),
    )
    .await;
    assert_eq!(status, 200, "{changed}");
    let demo_again = changed["token"].as_str().unwrap().to_owned();
    // demo ends its sessions too (the current one among them).
    let (_, devices) = call(first, "auth/sessions", Some(&demo_again), None).await;
    let hashes: Vec<Value> = devices
        .as_array()
        .unwrap()
        .iter()
        .map(|device| device["id_hash"].clone())
        .collect();
    let (status, body) = call(
        first,
        "auth/sessions/logout",
        Some(&demo_again),
        Some(json!({"session_id_hashes": hashes, "password": "a new passphrase"})),
    )
    .await;
    assert!(status == 200 || status == 204, "{status} {body}");
    assert_eq!(
        call(first, "users/@me", Some(&demo_again), None).await.0,
        401
    );
    // demo2's token and its connection go on: no new IDENTIFY, no RESUME.
    assert_eq!(call(first, "users/@me", Some(&demo2), None).await.0, 200);
    let (status, _) = patch(
        first,
        "users/@me/settings",
        &demo2,
        json!({"theme": "dark"}),
    )
    .await;
    assert_eq!(status, 200);
    watch2.until("USER_SETTINGS_UPDATE", |_| true).await;
    assert_eq!(worlds.first.gateway().identifies(), identifies);
    assert_eq!(worlds.first.gateway().resumes(), resumes);
    watch2.connection.close().await;
}

#[tokio::test(flavor = "multi_thread")]
async fn held_ready_waits_for_the_release() {
    // Multi-instance plan, Task 18: a client's accounts must not wait for each other; its
    // test holds one world's gateway while the other's answers.
    let worlds = spawn();
    let first = worlds.first.instance_url.clone();
    let token = token_of(&first, DEMO_LOGIN).await;
    let control = worlds.first.gateway();
    control.hold_ready(true);
    let held = tokio::spawn({
        let token = token.clone();
        async move { ready_of(&first, &token).await }
    });
    // The other world answers meanwhile.
    let second = &worlds.second.instance_url;
    let other = token_of(second, OTHER_LOGIN).await;
    let ready = ready_of(second, &other)
        .await
        .expect("the second world's READY");
    assert_eq!(ready["user"]["id"], json!(OTHER_ID));
    tokio::time::sleep(Duration::from_millis(300)).await;
    assert!(!held.is_finished(), "READY came while held");
    assert_eq!(control.identifies(), 0);

    control.hold_ready(false);
    let ready = tokio::time::timeout(STEP, held)
        .await
        .expect("READY after the release")
        .expect("the task")
        .expect("READY");
    assert_eq!(ready["user"]["id"], json!(DEMO_ID));
    assert_eq!(control.identifies(), 1);
}

#[tokio::test(flavor = "multi_thread")]
async fn spawn_on_port_starts_two_worlds_only_for_a_scenario_with_two() {
    assert!(
        DevWorlds::try_spawn_on_port(&fixtures(), "basic", 0)
            .expect("the scenario")
            .is_none()
    );
    let port = std::net::TcpListener::bind("127.0.0.1:0")
        .unwrap()
        .local_addr()
        .unwrap()
        .port();
    let worlds = DevWorlds::try_spawn_on_port(&fixtures(), "multi", port)
        .expect("the scenario")
        .expect("two worlds");
    assert_eq!(worlds.first.instance_url.port(), Some(port));
    assert_eq!(worlds.second.instance_url.host_str(), Some("localhost"));
    let api = discovery(&worlds.second.instance_url).await["endpoints"]["api"]
        .as_str()
        .map(|api| Url::parse(api).unwrap())
        .expect("an API endpoint");
    assert_eq!(api.origin(), worlds.second.instance_url.origin());
}

/// The security tests' redirect step (multi-instance plan, Task 31): while it is set, an API
/// request of the first world is answered with a 307 to the same path and query on the origin
/// it names, before it is handled; the discovery document and the media are not redirected.
#[tokio::test(flavor = "multi_thread")]
async fn redirect_step_sends_api_requests_to_the_named_origin() {
    let worlds = spawn();
    let (first, second) = (&worlds.first.instance_url, &worlds.second.instance_url);
    let token = token_of(first, DEMO_LOGIN).await;
    worlds.first.redirect_api_to(Some(second.clone()));
    let response = http()
        .get(api(first, &format!("channels/{GENERAL}/messages?limit=5")))
        .header(AUTHORIZATION, &token)
        .send()
        .await
        .unwrap();
    assert_eq!(response.status().as_u16(), 307);
    let location = response.headers()["location"].to_str().unwrap().to_owned();
    assert_eq!(
        location,
        api(second, &format!("channels/{GENERAL}/messages?limit=5")).as_str()
    );
    assert!(discovery(first).await["endpoints"]["api"].is_string());
    // The request was logged, with its token, before it was redirected.
    assert!(
        worlds
            .first
            .request_log()
            .entries()
            .iter()
            .any(|seen| seen.path.ends_with("/messages") && matches!(seen.auth, AuthSeen::Own(_)))
    );
    worlds.first.redirect_api_to(None);
    let (status, _) = call(first, "users/@me", Some(&token), None).await;
    assert_eq!(status, 200);
}

/// The security tests' upload step (multi-instance plan, Task 31): while it is set, the first
/// world's upload URLs name the origin it names; the other world does not know them.
#[tokio::test(flavor = "multi_thread")]
async fn upload_step_names_the_other_worlds_origin() {
    let worlds = DevWorlds::spawn(&fixtures(), "multi_presigned");
    let (first, second) = (&worlds.first.instance_url, &worlds.second.instance_url);
    let token = token_of(first, DEMO_LOGIN).await;
    let presign = json!({"attachments": [{"id": "0", "filename": "a.png", "file_size": 10}]});
    let upload_url = |answer: &Value| {
        Url::parse(answer["attachments"][0]["upload_url"].as_str().unwrap()).unwrap()
    };
    let path = format!("channels/{GENERAL}/attachments");
    let (status, answer) = call(first, &path, Some(&token), Some(presign.clone())).await;
    assert_eq!(status, 200, "{answer}");
    assert_eq!(upload_url(&answer).origin(), first.origin());

    worlds.first.upload_urls_on(Some(second.clone()));
    let (status, answer) = call(first, &path, Some(&token), Some(presign)).await;
    assert_eq!(status, 200, "{answer}");
    let elsewhere = upload_url(&answer);
    assert_eq!(elsewhere.origin(), second.origin());
    let response = http()
        .put(elsewhere)
        .body(vec![0_u8; 10])
        .send()
        .await
        .unwrap();
    assert_eq!(
        response.status().as_u16(),
        403,
        "the other world does not know it"
    );
}

/// `[voice] soundboard` is each world's own (#1407 across accounts): in `multi_soundboard`
/// the first world is the fork server as it is today (the routes served, no
/// `features.soundboard`), the second an upstream-like server (no key, every soundboard route
/// a 404 `NOT_FOUND`). `multi` keeps the default on both worlds.
#[tokio::test(flavor = "multi_thread")]
async fn soundboard_is_per_world() {
    let worlds = DevWorlds::spawn(&fixtures(), "multi_soundboard");
    let first = &worlds.first.instance_url;
    let second = &worlds.second.instance_url;
    for world in [first, second] {
        assert!(
            discovery(world).await["features"]
                .get("soundboard")
                .is_none(),
            "{world}: no key"
        );
    }
    let demo = token_of(first, DEMO_LOGIN).await;
    let other = token_of(second, OTHER_LOGIN).await;
    let (status, sounds) = call(first, "soundboard-default-sounds", Some(&demo), None).await;
    assert_eq!(status, 200, "{sounds}");
    assert!(sounds.is_array(), "{sounds}");
    let (status, answer) = call(second, "soundboard-default-sounds", Some(&other), None).await;
    assert_eq!(status, 404, "{answer}");
    assert_eq!(answer["code"], "NOT_FOUND");
    let (status, answer) = call(
        second,
        &format!("guilds/{GUILD}/soundboard-sounds"),
        Some(&other),
        None,
    )
    .await;
    assert_eq!(status, 404, "{answer}");
    // Entrance sounds are upstream's: the second world has them.
    let (status, answer) = call(second, "users/@me/entrance-sounds", Some(&other), None).await;
    assert_eq!(status, 200, "{answer}");

    // `multi`: the default (served, unadvertised) on both worlds.
    let worlds = spawn();
    for (world, login) in [
        (&worlds.first.instance_url, DEMO_LOGIN),
        (&worlds.second.instance_url, OTHER_LOGIN),
    ] {
        let token = token_of(world, login).await;
        let (status, answer) = call(world, "soundboard-default-sounds", Some(&token), None).await;
        assert_eq!(status, 200, "{world}: {answer}");
    }
}
