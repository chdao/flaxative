//! The bio's custom emoji on the devserver (Bio editor spec §3.6, §6, §9.3; plan Task 3):
//! `PATCH /users/@me` rewrites the global bio's custom emoji as the server does
//! (`fluxer_api/src/api/user/services/UserAccountProfileService.ts:146-170`,
//! `api/utils/EmojiUtils.ts:43-74, 194-198`), after checking its length; the member bio of
//! `PATCH /guilds/{g}/members/@me` is stored as sent
//! (`api/guild/services/member/GuildMemberOperationsService.ts:798-811`). The rewriting
//! itself is tabled in `profile_edit.rs`'s unit tests; these go through HTTP and the gateway.
//! Nothing leaves the loopback interface.

use std::path::PathBuf;
use std::time::Duration;

use fluxer_api::ApiClient;
use fluxer_devserver::{DEMO_LOGIN, DEMO_PASSWORD, DevServer};
use fluxer_gateway::{Compression, Connection, ConnectionEvent, GatewayMachine};
use fluxer_proto::gateway::ClientProperties;
use fluxer_proto::{GatewayEvent, LoginRequest, LoginResponse, Snowflake};
use reqwest::header::AUTHORIZATION;
use reqwest::{Method, StatusCode};
use secrecy::SecretString;
use serde_json::{Value, json};
use url::Url;
use uuid::Uuid;

const ME: Snowflake = Snowflake(1_554_240_000_000_000_001);
const FORKED: Snowflake = Snowflake(1_554_245_914_976_059_392);
/// "Studio", the `profile_bio` scenario's community, and its emoji.
const STUDIO: Snowflake = Snowflake(1_554_245_914_976_059_450);
const WAVE: &str = "<:wave:1554247000000000051>";
const PARTY: &str = "<a:party:1554247000000000052>";
/// The saved bio of `fixtures/profile_bio/profile_charlie.json`.
const SAVED_BIO: &str = "Runs the **Forked** instance with <@1554240000000000002> \
    <:wave:1554247000000000051>\nSay hi in <#1554245923565993984>!";
const STEP: Duration = Duration::from_secs(20);

fn fixtures() -> PathBuf {
    PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../../fixtures")
}

struct Session {
    server: DevServer,
    http: reqwest::Client,
    token: String,
    gateway: Option<Connection>,
}

impl Session {
    /// Signs in; with `gateway`, also connects and waits for `READY`.
    async fn start(scenario: &str, gateway: bool) -> Self {
        let server = DevServer::spawn(&fixtures(), scenario);
        let anonymous = ApiClient::new(server.instance_url.clone(), Uuid::nil());
        let LoginResponse::Ok(session) = anonymous
            .login(&LoginRequest {
                login: DEMO_LOGIN.to_owned(),
                password: DEMO_PASSWORD.to_owned(),
            })
            .await
            .unwrap()
        else {
            panic!("the demo login asked for MFA");
        };
        let token = session.token;
        let gateway = if gateway {
            let url = Url::parse(&anonymous.discover().await.unwrap().endpoints.gateway).unwrap();
            let machine = GatewayMachine::new(
                SecretString::from(token.clone()),
                ClientProperties::default(),
            )
            .with_seed(7)
            .with_compression(Compression::None);
            let mut connection = Connection::connect(url, machine).await.unwrap();
            loop {
                if let GatewayEvent::Ready(_) = next_dispatch(&mut connection).await {
                    break;
                }
            }
            Some(connection)
        } else {
            None
        };
        Self {
            server,
            http: reqwest::Client::new(),
            token,
            gateway,
        }
    }

    async fn call(&self, method: Method, path: &str, body: Option<Value>) -> (StatusCode, Value) {
        let mut request = self
            .http
            .request(method, format!("{}api/v1{path}", self.server.instance_url))
            .header(AUTHORIZATION, &self.token);
        if let Some(body) = body {
            request = request.json(&body);
        }
        let response = request.send().await.unwrap();
        let status = response.status();
        let bytes = response.bytes().await.unwrap();
        let body = if bytes.is_empty() {
            Value::Null
        } else {
            serde_json::from_slice(&bytes).unwrap()
        };
        (status, body)
    }

    /// `PATCH /users/@me` with `bio`: the status and the answer.
    async fn save_bio(&self, bio: &str) -> (StatusCode, Value) {
        self.call(Method::PATCH, "/users/@me", Some(json!({ "bio": bio })))
            .await
    }

    /// The stored global bio, as `GET /users/@me` answers it.
    async fn stored_bio(&self) -> Value {
        self.call(Method::GET, "/users/@me", None).await.1["bio"].clone()
    }

    /// `GET /users/{me}/profile`, in `guild` when given.
    async fn profile(&self, guild: Option<Snowflake>) -> Value {
        let query = guild
            .map(|guild| format!("?guild_id={guild}"))
            .unwrap_or_default();
        let (status, body) = self
            .call(Method::GET, &format!("/users/{ME}/profile{query}"), None)
            .await;
        assert_eq!(status, StatusCode::OK, "{body}");
        body
    }

    async fn discovery_default_rule(&self) -> Value {
        let discovery: Value = reqwest::get(format!(
            "{}api/.well-known/fluxer",
            self.server.instance_url
        ))
        .await
        .unwrap()
        .json()
        .await
        .unwrap();
        discovery["limits"]["rules"]
            .as_array()
            .unwrap()
            .iter()
            .find(|rule| rule["id"] == "default")
            .unwrap()
            .clone()
    }

    /// The bio of the next `USER_UPDATE`; other dispatches are skipped.
    async fn user_update_bio(&mut self) -> Option<String> {
        let gateway = self.gateway.as_mut().expect("started without the gateway");
        let deadline = tokio::time::Instant::now() + STEP;
        loop {
            let event = tokio::time::timeout_at(deadline, next_dispatch(gateway))
                .await
                .expect("no USER_UPDATE arrived");
            if let GatewayEvent::UserUpdate(user) = event {
                return user.bio;
            }
        }
    }
}

async fn next_dispatch(connection: &mut Connection) -> GatewayEvent {
    loop {
        let event = tokio::time::timeout(STEP, connection.next())
            .await
            .expect("no gateway event in time")
            .expect("the connection stopped");
        if let ConnectionEvent::Dispatch(_, event) = event {
            return event;
        }
    }
}

#[tokio::test]
async fn scenarios_announce_the_grant_and_hold_the_saved_bio() {
    for (scenario, granted) in [("profile_bio", 1), ("profile_bio_plain", 0)] {
        let session = Session::start(scenario, false).await;
        let default = session.discovery_default_rule().await;
        assert_eq!(
            default["overrides"]["feature_global_expressions"], granted,
            "{scenario}: {default}"
        );
        assert_eq!(
            session.profile(None).await["user_profile"]["bio"],
            SAVED_BIO,
            "{scenario}"
        );
        // Studio and its two emoji, one of them animated.
        let (status, emojis) = session
            .call(Method::GET, &format!("/guilds/{STUDIO}/emojis"), None)
            .await;
        assert_eq!(status, StatusCode::OK, "{scenario}: {emojis}");
        let names: Vec<(&str, bool)> = emojis
            .as_array()
            .unwrap()
            .iter()
            .map(|emoji| {
                (
                    emoji["name"].as_str().unwrap(),
                    emoji["animated"].as_bool().unwrap(),
                )
            })
            .collect();
        assert_eq!(names, [("wave", false), ("party", true)], "{scenario}");
    }
}

#[tokio::test]
async fn patch_answers_the_rewritten_bio() {
    let sent = format!("{WAVE} {PARTY} <:gone:1> `<:gone:1>` <@1554240000000000002>");
    for (scenario, expected) in [
        (
            "profile_bio",
            format!("{WAVE} {PARTY} :gone: `<:gone:1>` <@1554240000000000002>"),
        ),
        (
            "profile_bio_plain",
            ":wave: :party: :gone: `<:gone:1>` <@1554240000000000002>".to_owned(),
        ),
    ] {
        let session = Session::start(scenario, false).await;
        let (status, answer) = session.save_bio(&sent).await;
        assert_eq!(status, StatusCode::OK, "{scenario}: {answer}");
        assert_eq!(answer["bio"], expected.as_str(), "{scenario}");
        assert_eq!(session.stored_bio().await, expected.as_str(), "{scenario}");
        assert_eq!(
            session.profile(None).await["user_profile"]["bio"],
            expected.as_str(),
            "{scenario}"
        );
    }
}

#[tokio::test]
async fn user_update_carries_it() {
    let mut session = Session::start("profile_bio_plain", true).await;
    let (status, answer) = session
        .save_bio(&format!("Hello {WAVE} ```{WAVE}```"))
        .await;
    assert_eq!(status, StatusCode::OK, "{answer}");
    let expected = format!("Hello :wave: ```{WAVE}```");
    assert_eq!(answer["bio"], expected.as_str());
    assert_eq!(
        session.user_update_bio().await.as_deref(),
        Some(expected.as_str())
    );
}

#[tokio::test]
async fn length_is_checked_before_rewriting() {
    // The schema's 320 units (`UserRequestSchemas.ts`), then `processBioUpdate`'s
    // `max_bio_length` (`UserAccountProfileService.ts:146-150`), are checked on the bio as sent;
    // only then is it sanitized (`:151-162`). A bio over either limit is refused even when its
    // rewritten form would fit.
    let session = Session::start("profile_bio_plain", false).await;
    let over_schema = format!("{}{WAVE}", "x".repeat(320 - WAVE.len() + 1));
    let (status, answer) = session.save_bio(&over_schema).await;
    assert_eq!(status, StatusCode::BAD_REQUEST, "{answer}");
    assert_eq!(answer["errors"][0]["path"], "bio", "{answer}");
    assert_eq!(answer["errors"][0]["code"], "STRING_LENGTH_INVALID");
    assert_eq!(session.stored_bio().await, Value::Null);
    let at = format!("{}{WAVE}", "x".repeat(320 - WAVE.len()));
    let (status, answer) = session.save_bio(&at).await;
    assert_eq!(status, StatusCode::OK, "{answer}");
    let expected = format!("{}:wave:", "x".repeat(320 - WAVE.len()));
    assert_eq!(answer["bio"], expected.as_str());

    // `profile_restricted`: `max_bio_length` 64, no grant; Forked's `blobwave`.
    let session = Session::start("profile_restricted", false).await;
    let blobwave = "<:blobwave:1554247000000000001>";
    let over = format!("{}{blobwave}", "x".repeat(64 - blobwave.len() + 1));
    let (status, answer) = session.save_bio(&over).await;
    assert_eq!(status, StatusCode::BAD_REQUEST, "{answer}");
    assert_eq!(answer["errors"][0]["path"], "bio", "{answer}");
    assert_eq!(answer["errors"][0]["code"], "CONTENT_EXCEEDS_MAX_LENGTH");
    assert_eq!(session.stored_bio().await, Value::Null);
    let at = format!("{}{blobwave}", "x".repeat(64 - blobwave.len()));
    let (status, answer) = session.save_bio(&at).await;
    assert_eq!(status, StatusCode::OK, "{answer}");
    let expected = format!("{}:blobwave:", "x".repeat(64 - blobwave.len()));
    assert_eq!(answer["bio"], expected.as_str());
}

#[tokio::test]
async fn member_bio_is_stored_as_sent() {
    // The community bio is not sanitized (`GuildMemberOperationsService.ts:798-811`), whatever
    // the grant: `community_profile` has none.
    let session = Session::start("community_profile", false).await;
    let bio = "<:gone:1> <:blobwave:1554247000000000001> <a:gone:2>";
    let (status, answer) = session
        .call(
            Method::PATCH,
            &format!("/guilds/{FORKED}/members/@me"),
            Some(json!({ "bio": bio })),
        )
        .await;
    assert_eq!(status, StatusCode::OK, "{answer}");
    assert_eq!(
        session.profile(Some(FORKED)).await["guild_member_profile"]["bio"],
        bio
    );
}
