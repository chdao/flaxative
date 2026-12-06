//! Profile editing on the devserver (Profile plan, Task 4; spec §5): `PATCH /users/@me` with
//! the profile members, the events it causes, the pictures it serves and the `[profile]`
//! scenario's knobs and remote steps. Requests go through `fluxer-api` where it has the call
//! and the answer is a success; refusals are read with plain `reqwest` so that the field code
//! can be checked. Events come through the real gateway client. Nothing leaves the loopback
//! interface.

use std::path::PathBuf;
use std::time::Duration;

use fluxer_api::ApiClient;
use fluxer_devserver::images::{Kind, encode, frames};
use fluxer_devserver::{DEMO_LOGIN, DEMO_PASSWORD, DevServer};
use fluxer_gateway::{Compression, Connection, ConnectionEvent, GatewayMachine};
use fluxer_proto::gateway::ClientProperties;
use fluxer_proto::models::{Secret, SudoVerification, UserProfileQuery};
use fluxer_proto::{
    GatewayEvent, GuildMember, LoginRequest, LoginResponse, Snowflake, UserPatch, UserPrivate,
};
use reqwest::header::AUTHORIZATION;
use reqwest::{Method, StatusCode};
use secrecy::SecretString;
use serde_json::{Value, json};
use url::Url;
use uuid::Uuid;

/// The signed-in user (charlie), ada, and the community they share.
const ME: Snowflake = Snowflake(1_554_240_000_000_000_001);
const ADA: Snowflake = Snowflake(1_554_240_000_000_000_002);
const FORKED: Snowflake = Snowflake(1_554_245_914_976_059_392);
const STEP: Duration = Duration::from_secs(20);
/// The identity check's header.
const SUDO_HEADER: &str = "x-fluxer-sudo-mode-jwt";

fn fixtures() -> PathBuf {
    PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../../fixtures")
}

struct Session {
    server: DevServer,
    api: ApiClient,
    http: reqwest::Client,
    token: String,
    gateway: Connection,
}

impl Session {
    async fn start(scenario: &str) -> Self {
        let server = DevServer::spawn(&fixtures(), scenario);
        let anonymous = ApiClient::new(server.instance_url.clone(), Uuid::nil());
        let response = anonymous
            .login(&LoginRequest {
                login: DEMO_LOGIN.to_owned(),
                password: DEMO_PASSWORD.to_owned(),
            })
            .await
            .unwrap();
        let LoginResponse::Ok(session) = response else {
            panic!("the demo login asked for MFA");
        };
        let token = session.token;
        let gateway_url =
            Url::parse(&anonymous.discover().await.unwrap().endpoints.gateway).unwrap();
        let machine = GatewayMachine::new(
            SecretString::from(token.clone()),
            ClientProperties::default(),
        )
        .with_seed(7)
        .with_compression(Compression::None);
        let mut gateway = Connection::connect(gateway_url, machine).await.unwrap();
        loop {
            if let GatewayEvent::Ready(_) = next_dispatch(&mut gateway).await {
                break;
            }
        }
        Self {
            api: anonymous.with_token(SecretString::from(token.clone())),
            server,
            http: reqwest::Client::new(),
            token,
            gateway,
        }
    }

    /// A JSON call with extra headers: the status, the headers and the body.
    async fn call_with(
        &self,
        method: Method,
        path: &str,
        body: Option<Value>,
        sudo: Option<&str>,
    ) -> (StatusCode, reqwest::header::HeaderMap, Value) {
        let mut request = self
            .http
            .request(method, format!("{}api/v1{path}", self.server.instance_url))
            .header(AUTHORIZATION, &self.token);
        if let Some(token) = sudo {
            request = request.header(SUDO_HEADER, token);
        }
        if let Some(body) = body {
            request = request.json(&body);
        }
        let response = request.send().await.unwrap();
        let status = response.status();
        let headers = response.headers().clone();
        let bytes = response.bytes().await.unwrap();
        let body = if bytes.is_empty() {
            Value::Null
        } else {
            serde_json::from_slice(&bytes).unwrap()
        };
        (status, headers, body)
    }

    async fn patch(&self, body: Value) -> (StatusCode, Value) {
        let (status, _, body) = self
            .call_with(Method::PATCH, "/users/@me", Some(body), None)
            .await;
        (status, body)
    }

    async fn me(&self) -> Value {
        self.call_with(Method::GET, "/users/@me", None, None)
            .await
            .2
    }

    /// `GET /media/{path}`: the status, the content type and the bytes.
    async fn media(&self, path: &str) -> (StatusCode, String, Vec<u8>) {
        let response = self
            .http
            .get(format!("{}media/{path}", self.server.instance_url))
            .send()
            .await
            .unwrap();
        let status = response.status();
        let content_type = response
            .headers()
            .get(reqwest::header::CONTENT_TYPE)
            .and_then(|value| value.to_str().ok())
            .unwrap_or_default()
            .to_owned();
        (
            status,
            content_type,
            response.bytes().await.unwrap().to_vec(),
        )
    }

    /// The next dispatch that `pick` accepts; others are skipped.
    async fn next<T>(&mut self, mut pick: impl FnMut(GatewayEvent) -> Option<T>) -> T {
        let deadline = tokio::time::Instant::now() + STEP;
        loop {
            let event = tokio::time::timeout_at(deadline, next_dispatch(&mut self.gateway))
                .await
                .expect("the expected dispatch did not arrive");
            if let Some(found) = pick(event) {
                return found;
            }
        }
    }

    async fn user_update(&mut self) -> Box<UserPrivate> {
        self.next(|event| match event {
            GatewayEvent::UserUpdate(user) => Some(user),
            _ => None,
        })
        .await
    }

    /// The next `USER_UPDATE` or `GUILD_MEMBER_UPDATE`.
    async fn own_event(&mut self) -> OwnEvent {
        self.next(|event| match event {
            GatewayEvent::UserUpdate(user) => Some(OwnEvent::User(user)),
            GatewayEvent::GuildMemberUpdate { guild_id, member } => {
                Some(OwnEvent::Member(guild_id, member))
            }
            _ => None,
        })
        .await
    }
}

#[derive(Debug)]
enum OwnEvent {
    User(Box<UserPrivate>),
    Member(Snowflake, Box<GuildMember>),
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

/// The field error of a 400 `INVALID_FORM_BODY`: its path and code.
fn field_error(body: &Value) -> (String, String) {
    assert_eq!(body["code"], "INVALID_FORM_BODY", "{body}");
    let error = &body["errors"][0];
    (
        error["path"].as_str().unwrap_or_default().to_owned(),
        error["code"].as_str().unwrap_or_default().to_owned(),
    )
}

fn base64(bytes: &[u8]) -> String {
    const ALPHABET: &[u8; 64] = b"ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789+/";
    let mut out = String::with_capacity(bytes.len().div_ceil(3) * 4);
    for chunk in bytes.chunks(3) {
        let b = [
            chunk[0],
            chunk.get(1).copied().unwrap_or(0),
            chunk.get(2).copied().unwrap_or(0),
        ];
        let n = (u32::from(b[0]) << 16) | (u32::from(b[1]) << 8) | u32::from(b[2]);
        for (i, shift) in [18, 12, 6, 0].into_iter().enumerate() {
            if i <= chunk.len() {
                out.push(char::from(ALPHABET[((n >> shift) & 63) as usize]));
            } else {
                out.push('=');
            }
        }
    }
    out
}

/// A picture of `seed` in `content_type`, as a `data:` URI, and its bytes.
fn picture(seed: &str, content_type: &str) -> (String, Vec<u8>) {
    let image = frames(Kind::Avatar, seed, false).remove(0);
    let (written, bytes) = encode(&image, content_type);
    (format!("data:{written};base64,{}", base64(&bytes)), bytes)
}

fn text_patch() -> UserPatch {
    UserPatch {
        global_name: Some(Some("Charlie D.".to_owned())),
        pronouns: Some(Some("they/them".to_owned())),
        bio: Some(Some("Writes a native client.".to_owned())),
        accent_color: Some(Some(0x00ab_cdef)),
        ..UserPatch::default()
    }
}

#[tokio::test]
async fn text_fields_are_stored_and_sent_as_user_update() {
    let mut session = Session::start("profile").await;
    let saved = session
        .api
        .update_profile(&text_patch(), None)
        .await
        .unwrap()
        .value;
    assert_eq!(saved.id, ME);
    assert_eq!(saved.global_name.as_deref(), Some("Charlie D."));
    assert_eq!(saved.pronouns.as_deref(), Some("they/them"));
    assert_eq!(saved.bio.as_deref(), Some("Writes a native client."));
    assert_eq!(saved.accent_color, Some(0x00ab_cdef));
    let event = session.user_update().await;
    assert_eq!(event.global_name.as_deref(), Some("Charlie D."));
    assert_eq!(event.bio.as_deref(), Some("Writes a native client."));
    let me = session.me().await;
    assert_eq!(me["pronouns"], "they/them");
    assert_eq!(me["accent_color"], 0x00ab_cdef);
}

/// A session that starts after a save gets the saved profile in its `READY`, as from
/// `GET /users/@me` (#1104).
#[tokio::test]
async fn ready_of_a_new_session_has_the_saved_profile() {
    let session = Session::start("profile").await;
    session
        .api
        .update_profile(&text_patch(), None)
        .await
        .unwrap();
    let gateway_url = Url::parse(&session.api.discover().await.unwrap().endpoints.gateway).unwrap();
    let machine = GatewayMachine::new(
        SecretString::from(session.token.clone()),
        ClientProperties::default(),
    )
    .with_seed(8)
    .with_compression(Compression::None);
    let mut gateway = Connection::connect(gateway_url, machine).await.unwrap();
    let ready = loop {
        if let GatewayEvent::Ready(ready) = next_dispatch(&mut gateway).await {
            break ready;
        }
    };
    let user = &ready.user;
    assert_eq!(user.id, ME);
    assert_eq!(user.global_name.as_deref(), Some("Charlie D."));
    assert_eq!(user.pronouns.as_deref(), Some("they/them"));
    assert_eq!(user.bio.as_deref(), Some("Writes a native client."));
    assert_eq!(user.accent_color, Some(0x00ab_cdef));
}

#[tokio::test]
async fn null_clears() {
    let mut session = Session::start("profile").await;
    session
        .api
        .update_profile(&text_patch(), None)
        .await
        .unwrap();
    session.user_update().await;
    let clear = UserPatch {
        global_name: Some(None),
        pronouns: Some(None),
        bio: Some(None),
        accent_color: Some(None),
        ..UserPatch::default()
    };
    let saved = session
        .api
        .update_profile(&clear, None)
        .await
        .unwrap()
        .value;
    assert_eq!(saved.global_name, None);
    assert_eq!(saved.pronouns, None);
    assert_eq!(saved.bio, None);
    assert_eq!(saved.accent_color, None);
    let event = session.user_update().await;
    assert_eq!(event.global_name, None);
    let me = session.me().await;
    assert!(me["bio"].is_null(), "{me}");
    assert!(me["global_name"].is_null(), "{me}");
}

/// Profile local time (#1094): the zone and its flags are stored, `null` unsets the zone,
/// and a zone that is no identifier is refused.
#[tokio::test]
async fn time_zone_is_stored() {
    let mut session = Session::start("profile").await;
    let patch = UserPatch {
        timezone: Some(Some("Europe/Paris".to_owned())),
        timezone_privacy_flags: Some(2),
        ..UserPatch::default()
    };
    let saved = session
        .api
        .update_profile(&patch, None)
        .await
        .unwrap()
        .value;
    assert_eq!(saved.timezone.as_deref(), Some("Europe/Paris"));
    assert_eq!(saved.timezone_privacy_flags, Some(2));
    session.user_update().await;
    let unset = UserPatch {
        timezone: Some(None),
        ..UserPatch::default()
    };
    let saved = session
        .api
        .update_profile(&unset, None)
        .await
        .unwrap()
        .value;
    assert_eq!(saved.timezone, None);
    assert_eq!(saved.timezone_privacy_flags, Some(2));
    session.user_update().await;
    let bad = UserPatch {
        timezone: Some(Some("not a zone".to_owned())),
        ..UserPatch::default()
    };
    assert!(session.api.update_profile(&bad, None).await.is_err());
}

#[tokio::test]
async fn absent_members_stay() {
    let mut session = Session::start("profile").await;
    session
        .api
        .update_profile(&text_patch(), None)
        .await
        .unwrap();
    session.user_update().await;
    let only_bio = UserPatch {
        bio: Some(Some("Only the bio.".to_owned())),
        ..UserPatch::default()
    };
    let saved = session
        .api
        .update_profile(&only_bio, None)
        .await
        .unwrap()
        .value;
    assert_eq!(saved.bio.as_deref(), Some("Only the bio."));
    assert_eq!(saved.global_name.as_deref(), Some("Charlie D."));
    assert_eq!(saved.pronouns.as_deref(), Some("they/them"));
    assert_eq!(saved.accent_color, Some(0x00ab_cdef));
    assert_eq!(saved.username, "charlie");
    // A patch that changes nothing answers the user and sends no event.
    let same = session
        .api
        .update_profile(&only_bio, None)
        .await
        .unwrap()
        .value;
    assert_eq!(same.bio.as_deref(), Some("Only the bio."));
    session
        .api
        .update_profile(&text_patch(), None)
        .await
        .unwrap();
    let event = session.user_update().await;
    assert_eq!(
        event.bio.as_deref(),
        Some("Only the bio."),
        "first event is the bio's"
    );
    let event = session.user_update().await;
    assert_eq!(event.bio.as_deref(), Some("Writes a native client."));
}

#[tokio::test]
async fn empty_string_is_refused() {
    let session = Session::start("profile").await;
    for (member, code) in [
        ("global_name", "GLOBAL_NAME_LENGTH_INVALID"),
        ("pronouns", "STRING_LENGTH_INVALID"),
        ("bio", "STRING_LENGTH_INVALID"),
        ("username", "USERNAME_LENGTH_INVALID"),
        ("avatar", "BASE64_LENGTH_INVALID"),
        ("banner", "BASE64_LENGTH_INVALID"),
    ] {
        let (status, body) = session.patch(json!({ member: "" })).await;
        assert_eq!(status, StatusCode::BAD_REQUEST, "{member}: {body}");
        assert_eq!(field_error(&body), (member.to_owned(), code.to_owned()));
    }
    // Whitespace only is empty after the server trims it.
    let (_, body) = session.patch(json!({"bio": "   "})).await;
    assert_eq!(field_error(&body).1, "STRING_LENGTH_INVALID");
    // A refused patch changes nothing.
    let me = session.me().await;
    assert_eq!(me["global_name"], "Charlie");
}

#[tokio::test]
async fn too_long_and_reserved_names_are_refused_with_the_codes() {
    let session = Session::start("profile").await;
    let cases = [
        (
            json!({"global_name": "x".repeat(33)}),
            "global_name",
            "GLOBAL_NAME_LENGTH_INVALID",
        ),
        (
            json!({"global_name": "Everyone"}),
            "global_name",
            "GLOBAL_NAME_RESERVED_VALUE",
        ),
        (
            json!({"global_name": "a System Message"}),
            "global_name",
            "GLOBAL_NAME_CANNOT_CONTAIN_RESERVED_TERMS",
        ),
        (
            json!({"pronouns": "p".repeat(41)}),
            "pronouns",
            "STRING_LENGTH_INVALID",
        ),
        (
            json!({"bio": "b".repeat(321)}),
            "bio",
            "STRING_LENGTH_INVALID",
        ),
        (
            json!({"accent_color": 0x0100_0000}),
            "accent_color",
            "COLOR_VALUE_TOO_HIGH",
        ),
        (
            json!({"accent_color": -1}),
            "accent_color",
            "COLOR_VALUE_TOO_LOW",
        ),
        (json!({"bio": 5}), "bio", "INVALID_FORMAT"),
        (
            json!({"username": "u".repeat(33)}),
            "username",
            "USERNAME_LENGTH_INVALID",
        ),
        (
            json!({"username": "bad name"}),
            "username",
            "USERNAME_INVALID_CHARACTERS",
        ),
        (
            json!({"username": "HERE"}),
            "username",
            "USERNAME_RESERVED_VALUE",
        ),
        (
            json!({"username": "my_fluxer"}),
            "username",
            "USERNAME_CANNOT_CONTAIN_RESERVED_TERMS",
        ),
        (json!({"username": null}), "username", "INVALID_FORMAT"),
    ];
    for (body, path, code) in cases {
        let (status, answer) = session.patch(body.clone()).await;
        assert_eq!(status, StatusCode::BAD_REQUEST, "{body}: {answer}");
        assert_eq!(
            field_error(&answer),
            (path.to_owned(), code.to_owned()),
            "{body}"
        );
        assert!(
            answer["errors"][0]["message"]
                .as_str()
                .is_some_and(|message| !message.is_empty() && message != code),
            "{answer}"
        );
    }
    // Exactly at the limits is accepted; 32 UTF-16 units of a display name.
    let (status, body) = session
        .patch(json!({"global_name": "x".repeat(32), "pronouns": "p".repeat(40), "bio": "b".repeat(320)}))
        .await;
    assert_eq!(status, StatusCode::OK, "{body}");
    // The account's own bio limit is below the schema's on the restricted scenario.
    let restricted = Session::start("profile_restricted").await;
    let (_, body) = restricted.patch(json!({"bio": "b".repeat(65)})).await;
    assert_eq!(
        field_error(&body),
        ("bio".to_owned(), "CONTENT_EXCEEDS_MAX_LENGTH".to_owned())
    );
    let (status, _) = restricted.patch(json!({"bio": "b".repeat(64)})).await;
    assert_eq!(status, StatusCode::OK);
}

#[tokio::test]
async fn avatar_png_is_hashed_and_served() {
    let mut session = Session::start("profile").await;
    let (uri, bytes) = picture("png-avatar", "image/png");
    let patch = UserPatch {
        avatar: Some(Some(uri.clone())),
        ..UserPatch::default()
    };
    let saved = session
        .api
        .update_profile(&patch, None)
        .await
        .unwrap()
        .value;
    let hash = saved.avatar.clone().expect("an avatar hash");
    assert!(!hash.starts_with("a_"), "{hash}");
    assert_ne!(Some(hash.as_str()), Some("a_6d0f3b1e2c4a5978"));
    let event = session.user_update().await;
    assert_eq!(event.avatar.as_deref(), Some(hash.as_str()));
    let (status, content_type, served) = session.media(&format!("avatars/{ME}/{hash}.webp")).await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(content_type, "image/png");
    assert_eq!(served, bytes);
    // The same picture again keeps the hash; bare base64 is read as the server reads it.
    let bare = UserPatch {
        avatar: Some(Some(uri.split_once(',').unwrap().1.to_owned())),
        ..UserPatch::default()
    };
    let again = session.api.update_profile(&bare, None).await.unwrap().value;
    assert_eq!(again.avatar.as_deref(), Some(hash.as_str()));
    // Removing it clears the hash and the colour.
    let removed = session
        .api
        .update_profile(
            &UserPatch {
                avatar: Some(None),
                ..UserPatch::default()
            },
            None,
        )
        .await
        .unwrap()
        .value;
    assert_eq!(removed.avatar, None);
    assert_eq!(removed.avatar_color, None);
}

#[tokio::test]
async fn avatar_gif_gets_a_prefix_when_allowed_and_is_refused_when_not() {
    let session = Session::start("profile").await;
    let (gif, bytes) = picture("gif-avatar", "image/gif");
    let saved = session
        .api
        .update_profile(
            &UserPatch {
                avatar: Some(Some(gif.clone())),
                ..UserPatch::default()
            },
            None,
        )
        .await
        .unwrap()
        .value;
    let hash = saved.avatar.expect("an avatar hash");
    assert!(hash.starts_with("a_"), "{hash}");
    let (status, content_type, served) = session.media(&format!("avatars/{ME}/{hash}.webp")).await;
    assert_eq!(
        (status, content_type.as_str()),
        (StatusCode::OK, "image/gif")
    );
    assert_eq!(served, bytes, "sent byte for byte");
    // The format is read from the bytes, not from the URI.
    let mislabelled = format!("data:image/png;base64,{}", gif.split_once(',').unwrap().1);
    let saved = session.patch(json!({"avatar": mislabelled})).await.1;
    assert!(
        saved["avatar"].as_str().unwrap().starts_with("a_"),
        "{saved}"
    );

    let restricted = Session::start("profile_restricted").await;
    let (status, body) = restricted.patch(json!({"avatar": gif})).await;
    assert_eq!(status, StatusCode::BAD_REQUEST);
    assert_eq!(
        field_error(&body),
        (
            "avatar".to_owned(),
            "ANIMATED_AVATARS_REQUIRE_PREMIUM".to_owned()
        )
    );
    let (png, _) = picture("still", "image/png");
    let (status, body) = restricted.patch(json!({"avatar": png})).await;
    assert_eq!(status, StatusCode::OK, "{body}");
}

#[tokio::test]
async fn banner_refused_without_the_grant() {
    let (png, bytes) = picture("banner", "image/png");
    let restricted = Session::start("profile_restricted").await;
    let (status, body) = restricted.patch(json!({"banner": png.clone()})).await;
    assert_eq!(status, StatusCode::BAD_REQUEST);
    assert_eq!(
        field_error(&body),
        ("banner".to_owned(), "BANNERS_REQUIRE_PREMIUM".to_owned())
    );
    // Removing one is always allowed.
    let (status, _) = restricted.patch(json!({"banner": null})).await;
    assert_eq!(status, StatusCode::OK);

    let session = Session::start("profile").await;
    let (status, body) = session.patch(json!({"banner": png})).await;
    assert_eq!(status, StatusCode::OK, "{body}");
    let hash = body["banner"].as_str().expect("a banner hash").to_owned();
    let (status, _, served) = session.media(&format!("banners/{ME}/{hash}.webp")).await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(served, bytes);
}

#[tokio::test]
async fn image_over_the_limit_is_refused() {
    let session = Session::start("profile_restricted").await;
    // Noise does not compress: well over 64 KiB as a PNG.
    let mut state = 0x1234_5678_u32;
    let image = image::RgbaImage::from_fn(256, 256, |_, _| {
        state ^= state << 13;
        state ^= state >> 17;
        state ^= state << 5;
        image::Rgba(state.to_le_bytes())
    });
    let (_, bytes) = encode(&image, "image/png");
    assert!(bytes.len() > 65_536);
    let uri = format!("data:image/png;base64,{}", base64(&bytes));
    let (status, body) = session.patch(json!({"avatar": uri})).await;
    assert_eq!(status, StatusCode::BAD_REQUEST);
    assert_eq!(
        field_error(&body),
        ("avatar".to_owned(), "IMAGE_SIZE_EXCEEDS_LIMIT".to_owned())
    );
    assert_eq!(
        body["errors"][0]["message"],
        "Image size exceeds 65536 bytes."
    );
}

#[tokio::test]
async fn not_an_image_is_refused() {
    let session = Session::start("profile").await;
    for value in [
        json!("data:text/plain;base64,aGVsbG8="),
        json!("data:image/png;base64,aGVsbG8gd29ybGQ="),
        json!("not base64 at all!"),
        json!(42),
    ] {
        let (status, body) = session.patch(json!({"avatar": value.clone()})).await;
        assert_eq!(status, StatusCode::BAD_REQUEST, "{value}");
        let (path, code) = field_error(&body);
        assert_eq!(path, "avatar");
        assert!(
            code == "INVALID_IMAGE_FORMAT" || code == "INVALID_FORMAT",
            "{value}: {code}"
        );
    }
}

#[tokio::test]
async fn public_change_sends_guild_member_update_private_one_does_not() {
    let mut session = Session::start("profile").await;
    session
        .api
        .update_profile(
            &UserPatch {
                bio: Some(Some("private".to_owned())),
                ..UserPatch::default()
            },
            None,
        )
        .await
        .unwrap();
    session
        .api
        .update_profile(
            &UserPatch {
                global_name: Some(Some("Public".to_owned())),
                ..UserPatch::default()
            },
            None,
        )
        .await
        .unwrap();
    let OwnEvent::User(first) = session.own_event().await else {
        panic!("USER_UPDATE first");
    };
    assert_eq!(first.bio.as_deref(), Some("private"));
    let OwnEvent::User(second) = session.own_event().await else {
        panic!("a private change sends no GUILD_MEMBER_UPDATE");
    };
    assert_eq!(second.global_name.as_deref(), Some("Public"));
    let OwnEvent::Member(guild, member) = session.own_event().await else {
        panic!("a public change sends GUILD_MEMBER_UPDATE");
    };
    assert_eq!(guild, FORKED);
    let user = serde_json::to_value(&member.user).unwrap();
    assert_eq!(user["id"], ME.to_string());
    assert_eq!(user["global_name"], "Public");
    assert_eq!(user["username"], "charlie");
}

#[tokio::test]
async fn username_needs_the_identity_check() {
    let mut session = Session::start("profile").await;
    let patch = UserPatch {
        username: Some("charles_d".to_owned()),
        ..UserPatch::default()
    };
    let error = session.api.update_profile(&patch, None).await.unwrap_err();
    assert!(error.is_sudo_required(), "{error:?}");
    // The same name is no change and needs no check.
    let same = UserPatch {
        username: Some("charlie".to_owned()),
        ..UserPatch::default()
    };
    assert!(session.api.update_profile(&same, None).await.is_ok());
    let wrong = SudoVerification::password(Secret::new("nope"));
    let error = session
        .api
        .update_profile(&patch, Some(&wrong))
        .await
        .unwrap_err();
    assert!(!error.is_sudo_required());
    assert_eq!(session.me().await["username"], "charlie");
    let right = SudoVerification::password(Secret::new(DEMO_PASSWORD));
    let saved = session
        .api
        .update_profile(&patch, Some(&right))
        .await
        .unwrap();
    assert_eq!(saved.value.username, "charles_d");
    assert!(saved.token.is_some(), "the answer carries the token");
    assert_eq!(session.user_update().await.username, "charles_d");
    // The token answers the next check.
    let (_, headers, _) = session
        .call_with(
            Method::PATCH,
            "/users/@me",
            Some(json!({"username": "charles_e", "password": DEMO_PASSWORD})),
            None,
        )
        .await;
    let token = headers
        .get(SUDO_HEADER)
        .and_then(|value| value.to_str().ok())
        .expect("a token")
        .to_owned();
    let (status, _, body) = session
        .call_with(
            Method::PATCH,
            "/users/@me",
            Some(json!({"username": "charles_f"})),
            Some(&token),
        )
        .await;
    assert_eq!(status, StatusCode::OK, "{body}");
    assert_eq!(body["username"], "charles_f");
}

#[tokio::test]
async fn username_taken() {
    let session = Session::start("profile").await;
    for name in ["taken_name", "ADA", "Grace"] {
        let (status, body) = session
            .patch(json!({"username": name, "password": DEMO_PASSWORD}))
            .await;
        assert_eq!(status, StatusCode::BAD_REQUEST, "{name}");
        assert_eq!(
            field_error(&body),
            ("username".to_owned(), "USERNAME_ALREADY_TAKEN".to_owned())
        );
    }
    // The own name in another case is no taking.
    let (status, body) = session
        .patch(json!({"username": "Charlie", "password": DEMO_PASSWORD}))
        .await;
    assert_eq!(status, StatusCode::OK, "{body}");
    assert_eq!(body["username"], "Charlie");
}

#[tokio::test]
async fn username_rate_limit() {
    let session = Session::start("profile_restricted").await;
    for name in ["first_name", "second_name"] {
        let (status, body) = session
            .patch(json!({"username": name, "password": DEMO_PASSWORD}))
            .await;
        assert_eq!(status, StatusCode::OK, "{body}");
    }
    let (status, body) = session
        .patch(json!({"username": "third_name", "password": DEMO_PASSWORD}))
        .await;
    assert_eq!(status, StatusCode::BAD_REQUEST);
    assert_eq!(
        field_error(&body),
        (
            "username".to_owned(),
            "USERNAME_CHANGED_TOO_MANY_TIMES".to_owned()
        )
    );
    let message = body["errors"][0]["message"].as_str().unwrap();
    assert!(
        message
            .starts_with("You've changed your username too often recently. Please try again in "),
        "{message}"
    );
    assert_eq!(session.me().await["username"], "second_name");
}

#[tokio::test]
async fn avatar_rate_limit() {
    let session = Session::start("profile_restricted").await;
    for seed in ["one", "two"] {
        let (status, body) = session
            .patch(json!({"avatar": picture(seed, "image/png").0}))
            .await;
        assert_eq!(status, StatusCode::OK, "{body}");
    }
    let (status, body) = session
        .patch(json!({"avatar": picture("three", "image/png").0}))
        .await;
    assert_eq!(status, StatusCode::BAD_REQUEST);
    assert_eq!(
        field_error(&body),
        (
            "avatar".to_owned(),
            "AVATAR_CHANGED_TOO_MANY_TIMES".to_owned()
        )
    );
    // Removing it is not counted.
    let (status, _) = session.patch(json!({"avatar": null})).await;
    assert_eq!(status, StatusCode::OK);
}

#[tokio::test]
async fn profile_endpoint_reflects_the_change() {
    let session = Session::start("profile").await;
    let before = session
        .api
        .user_profile(ME, &UserProfileQuery::default())
        .await
        .unwrap();
    assert_eq!(before.user_profile.pronouns.as_deref(), Some("he/him"));
    let (banner, _) = picture("banner", "image/png");
    let (status, body) = session
        .patch(json!({
            "global_name": "Profiled",
            "bio": "New bio",
            "pronouns": null,
            "accent_color": 0x0012_3456,
            "banner": banner,
        }))
        .await;
    assert_eq!(status, StatusCode::OK, "{body}");
    let after = session
        .api
        .user_profile(ME, &UserProfileQuery::default())
        .await
        .unwrap();
    assert_eq!(after.user.global_name.as_deref(), Some("Profiled"));
    assert_eq!(after.user_profile.bio.as_deref(), Some("New bio"));
    assert_eq!(after.user_profile.pronouns, None);
    assert_eq!(after.user_profile.accent_color, Some(0x0012_3456));
    assert_eq!(
        after.user_profile.banner.as_deref(),
        body["banner"].as_str()
    );
}

#[tokio::test]
async fn remote_steps_dispatch() {
    let mut session = Session::start("profile").await;
    let script = session.server.profile_script();
    assert_eq!(script.names(), vec!["other-device", "ada-new-look"]);
    assert!(script.trigger("nope").is_err());

    script.trigger("other-device").unwrap();
    let OwnEvent::User(user) = session.own_event().await else {
        panic!("USER_UPDATE first");
    };
    assert_eq!(user.global_name.as_deref(), Some("Charlie (laptop)"));
    assert_eq!(user.bio.as_deref(), Some("Saved on another device."));
    assert_eq!(user.pronouns, None);
    assert_eq!(user.accent_color, Some(3_066_993));
    let OwnEvent::Member(guild, member) = session.own_event().await else {
        panic!("the display name is public");
    };
    assert_eq!(guild, FORKED);
    assert_eq!(
        serde_json::to_value(&member.user).unwrap()["global_name"],
        "Charlie (laptop)"
    );
    assert_eq!(session.me().await["global_name"], "Charlie (laptop)");

    script.trigger("ada-new-look").unwrap();
    // The user's own updates in their other communities come first.
    let (guild, user) = session
        .next(|event| match event {
            GatewayEvent::GuildMemberUpdate { guild_id, member } => {
                let user = serde_json::to_value(&member.user).unwrap();
                (user["id"] == ADA.to_string()).then_some((guild_id, user))
            }
            _ => None,
        })
        .await;
    assert_eq!(guild, FORKED);
    assert_eq!(user["id"], ADA.to_string());
    assert_eq!(user["global_name"], "Ada L.");
    assert_eq!(user["avatar"], "5ad1c0de");
    assert_eq!(user["username"], "ada");
    let profile = session
        .api
        .user_profile(ADA, &UserProfileQuery::default())
        .await
        .unwrap();
    assert_eq!(profile.user.global_name.as_deref(), Some("Ada L."));
}

#[tokio::test]
async fn mention_flags_still_work() {
    let mut session = Session::start("profile").await;
    let (status, body) = session.patch(json!({"mention_flags": 2})).await;
    assert_eq!(status, StatusCode::OK, "{body}");
    assert_eq!(body["mention_flags"], 2);
    assert_eq!(session.user_update().await.mention_flags, Some(2));
    let (status, body) = session
        .patch(json!({"mention_flags": 0, "bio": "both"}))
        .await;
    assert_eq!(status, StatusCode::OK, "{body}");
    assert!(body.get("mention_flags").is_none(), "{body}");
    assert_eq!(body["bio"], "both");
    let (status, _) = session.patch(json!({"mention_flags": 3})).await;
    assert_eq!(status, StatusCode::BAD_REQUEST);
    // The limit document agrees with the scenario's knobs.
    let discovery: Value = session
        .http
        .get(format!(
            "{}api/.well-known/fluxer",
            session.server.instance_url
        ))
        .send()
        .await
        .unwrap()
        .json()
        .await
        .unwrap();
    let limits = discovery["limits"].clone();
    let default = limits["rules"]
        .as_array()
        .unwrap()
        .iter()
        .find(|rule| rule["id"] == "default")
        .unwrap()
        .clone();
    assert_eq!(
        default["overrides"]["feature_animated_avatar"], 1,
        "{default}"
    );
    assert_eq!(default["overrides"]["feature_animated_banner"], 1);
    assert_eq!(default["overrides"]["max_bio_length"], 320);
    assert_eq!(default["overrides"]["avatar_max_size"], 10_485_760);
}

/// A username change on an instance with tags (#1093): `GET /users/check-tag` says whether a
/// `name#tag` is held (ada's, whatever the case), and the tag sent with a change is stored.
#[tokio::test]
async fn the_tag_is_checked_and_stored() {
    let mut session = Session::start("profile").await;
    assert!(session.api.check_tag("ADA", "0000").await.expect("checked"));
    assert!(!session.api.check_tag("ada", "4242").await.expect("checked"));
    assert!(
        !session
            .api
            .check_tag("nobody_here", "0000")
            .await
            .expect("checked")
    );
    let patch = UserPatch {
        discriminator: Some("4242".to_owned()),
        ..UserPatch::default()
    };
    let saved = session
        .api
        .update_profile(&patch, None)
        .await
        .unwrap()
        .value;
    assert_eq!(saved.discriminator, "4242");
    session.user_update().await;
    let bad = UserPatch {
        discriminator: Some("42".to_owned()),
        ..UserPatch::default()
    };
    assert!(session.api.update_profile(&bad, None).await.is_err());
}

/// `POST /users/@me/profile-badges/preview` (#1569): every badge of the own profile, each
/// `hidden` as the request asks, and the others as what people see; a bad body is refused.
#[tokio::test]
async fn badge_preview_answers_the_held_badges() {
    let session = Session::start("profile").await;
    let preview = session
        .api
        .preview_profile_badges(&fluxer_proto::models::ProfileBadgePreviewRequest {
            hidden_profile_badges: vec!["premium".to_owned()],
            ..Default::default()
        })
        .await
        .unwrap();
    let own: Vec<(&str, bool)> = preview
        .own_badges
        .iter()
        .map(|own| (own.badge.key.as_str(), own.hidden))
        .collect();
    assert_eq!(
        own,
        [
            ("staff", false),
            ("premium", true),
            ("custom:1445000000000000077", false)
        ]
    );
    let shown: Vec<&str> = preview
        .profile_badges
        .iter()
        .map(|badge| badge.key.as_str())
        .collect();
    assert_eq!(shown, ["staff", "custom:1445000000000000077"]);
    let (status, _, body) = session
        .call_with(
            Method::POST,
            "/users/@me/profile-badges/preview",
            Some(json!({ "hidden_profile_badges": [1] })),
            None,
        )
        .await;
    assert_eq!(status, StatusCode::BAD_REQUEST, "{body}");
}
