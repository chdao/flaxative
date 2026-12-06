//! `PATCH /users/@me/guilds/{guild_id|@me}/settings` and the status fields of
//! `PATCH /users/@me/settings` against `wiremock` (Daily use spec §3.3, §3.4), and the
//! notification settings' `PATCH /users/@me` (Desktop shell 14).

use std::collections::BTreeMap;
use std::time::Duration;

use fluxer_api::{ApiClient, ApiError, GuildKey};
use fluxer_proto::models::{
    ChannelOverride, CustomStatus, MessageNotifications, UserGuildSettings, UserGuildSettingsPatch,
    UserPatch, UserSettingsPatch,
};
use fluxer_proto::{Snowflake, UserStatus};
use secrecy::SecretString;
use serde_json::{Value, json};
use url::Url;
use uuid::Uuid;
use wiremock::matchers::{body_json, header, method, path};
use wiremock::{Mock, MockServer, ResponseTemplate};

const GUILD_SETTINGS: &str = include_str!("../../../fixtures/rest/user_guild_settings.json");
const DM_SETTINGS: &str = include_str!("../../../fixtures/rest/user_guild_settings_me.json");
const USER_SETTINGS: &str = include_str!("../../../fixtures/rest/user_settings_status.json");
const USER_ME: &str = include_str!("../../../fixtures/rest/user_me.json");
const TOKEN: &str = "flx_FIXTUREfixtureFIXTUREfixtureFIXTURE0";
const GUILD: Snowflake = Snowflake(1_554_245_914_976_059_392);

fn client(server: &MockServer) -> ApiClient {
    ApiClient::new(
        Url::parse(&server.uri()).expect("mock server URL"),
        Uuid::nil(),
    )
    .with_token(SecretString::from(TOKEN))
}

fn ok(body: &str) -> ResponseTemplate {
    ResponseTemplate::new(200).set_body_raw(body.to_owned(), "application/json")
}

#[tokio::test]
async fn guild_settings_path_guild_and_me() {
    let server = MockServer::start().await;
    Mock::given(method("PATCH"))
        .and(path(
            "/api/v1/users/@me/guilds/1554245914976059392/settings",
        ))
        .and(header("authorization", TOKEN))
        .and(body_json(json!({"muted": true})))
        .respond_with(ok(GUILD_SETTINGS))
        .expect(1)
        .mount(&server)
        .await;
    Mock::given(method("PATCH"))
        .and(path("/api/v1/users/@me/guilds/@me/settings"))
        .and(body_json(json!({"message_notifications": 1})))
        .respond_with(ok(DM_SETTINGS))
        .expect(1)
        .mount(&server)
        .await;
    let api = client(&server);

    let guild = api
        .patch_user_guild_settings(
            GuildKey::Guild(GUILD),
            &UserGuildSettingsPatch {
                muted: Some(true),
                ..UserGuildSettingsPatch::default()
            },
        )
        .await
        .expect("the guild's settings");
    assert_eq!(guild.guild_id, Some(GUILD));
    assert!(guild.muted);

    let dms = api
        .patch_user_guild_settings(
            GuildKey::Me,
            &UserGuildSettingsPatch {
                message_notifications: Some(MessageNotifications::OnlyMentions),
                ..UserGuildSettingsPatch::default()
            },
        )
        .await
        .expect("the DM settings");
    assert_eq!(dms.guild_id, None);
}

#[test]
fn guild_key_path_segment() {
    assert_eq!(GuildKey::Guild(GUILD).to_string(), "1554245914976059392");
    assert_eq!(GuildKey::Me.to_string(), "@me");
    assert_eq!(GuildKey::from(Some(GUILD)), GuildKey::Guild(GUILD));
    assert_eq!(GuildKey::from(None), GuildKey::Me);
}

/// The server replaces the stored overrides with the map it is sent, so a change to one
/// channel carries every other override, fields this client does not use included
/// (`unread_badges`, `flags`).
#[tokio::test]
async fn override_map_sent_whole() {
    let current: UserGuildSettings = serde_json::from_str(GUILD_SETTINGS).expect("fixture");
    let mut overrides: BTreeMap<Snowflake, ChannelOverride> = current.channel_overrides.clone();
    let changed = Snowflake(1_554_245_923_565_993_984);
    overrides.get_mut(&changed).expect("override").muted = false;

    let fixture: Value = serde_json::from_str(GUILD_SETTINGS).expect("fixture");
    let mut expected = fixture["channel_overrides"].clone();
    expected["1554245923565993984"]["muted"] = json!(false);

    let server = MockServer::start().await;
    Mock::given(method("PATCH"))
        .and(path(
            "/api/v1/users/@me/guilds/1554245914976059392/settings",
        ))
        .and(body_json(json!({"channel_overrides": expected})))
        .respond_with(ok(GUILD_SETTINGS))
        .expect(1)
        .mount(&server)
        .await;
    Mock::given(method("PATCH"))
        .and(path(
            "/api/v1/users/@me/guilds/1554245914976059392/settings",
        ))
        .and(body_json(json!({"channel_overrides": null})))
        .respond_with(ok(GUILD_SETTINGS))
        .expect(1)
        .mount(&server)
        .await;
    let api = client(&server);

    api.patch_user_guild_settings(
        GuildKey::Guild(GUILD),
        &UserGuildSettingsPatch {
            channel_overrides: Some(Some(overrides)),
            ..UserGuildSettingsPatch::default()
        },
    )
    .await
    .expect("whole map");
    api.patch_user_guild_settings(
        GuildKey::Guild(GUILD),
        &UserGuildSettingsPatch {
            channel_overrides: Some(None),
            ..UserGuildSettingsPatch::default()
        },
    )
    .await
    .expect("cleared map");
}

/// A status change carries the status and both reset fields, a custom status change only the
/// custom status: nothing else of the user's settings is written.
#[tokio::test]
async fn status_patch_only_set_fields() {
    let server = MockServer::start().await;
    Mock::given(method("PATCH"))
        .and(path("/api/v1/users/@me/settings"))
        .and(body_json(json!({
            "status": "dnd",
            "status_resets_at": "2026-11-14T19:00:00.000Z",
            "status_resets_to": "online",
        })))
        .respond_with(ok(USER_SETTINGS))
        .expect(1)
        .mount(&server)
        .await;
    Mock::given(method("PATCH"))
        .and(path("/api/v1/users/@me/settings"))
        .and(body_json(json!({
            "status": "invisible",
            "status_resets_at": null,
            "status_resets_to": null,
        })))
        .respond_with(ok(USER_SETTINGS))
        .expect(1)
        .mount(&server)
        .await;
    Mock::given(method("PATCH"))
        .and(path("/api/v1/users/@me/settings"))
        .and(body_json(json!({"custom_status": null})))
        .respond_with(ok(USER_SETTINGS))
        .expect(1)
        .mount(&server)
        .await;
    Mock::given(method("PATCH"))
        .and(path("/api/v1/users/@me/settings"))
        .and(body_json(json!({
            "trusted_domains": ["example.com"],
            "default_hide_muted_channels": true,
        })))
        .respond_with(ok(USER_SETTINGS))
        .expect(1)
        .mount(&server)
        .await;
    let api = client(&server);

    let settings = api
        .patch_user_settings(&UserSettingsPatch {
            status: Some(UserStatus::Dnd),
            status_resets_at: Some(Some("2026-11-14T19:00:00Z".parse().expect("timestamp"))),
            status_resets_to: Some(Some(UserStatus::Online)),
            ..UserSettingsPatch::default()
        })
        .await
        .expect("timed status");
    assert_eq!(settings.status(), UserStatus::Dnd);
    api.patch_user_settings(&UserSettingsPatch {
        status: Some(UserStatus::Invisible),
        status_resets_at: Some(None),
        status_resets_to: Some(None),
        ..UserSettingsPatch::default()
    })
    .await
    .expect("status");
    api.patch_user_settings(&UserSettingsPatch {
        custom_status: Some(None::<CustomStatus>),
        ..UserSettingsPatch::default()
    })
    .await
    .expect("custom status cleared");
    api.patch_user_settings(&UserSettingsPatch {
        trusted_domains: Some(vec!["example.com".to_owned()]),
        default_hide_muted_channels: Some(true),
        ..UserSettingsPatch::default()
    })
    .await
    .expect("synced chat settings");
}

/// A settings write is not repeated after a 429: the caller sees the wait.
#[tokio::test]
async fn rate_limited_guild_settings_surface_429() {
    let server = MockServer::start().await;
    Mock::given(method("PATCH"))
        .and(path("/api/v1/users/@me/guilds/@me/settings"))
        .respond_with(
            ResponseTemplate::new(429)
                .insert_header("retry-after", "2")
                .set_body_raw(
                    r#"{"code":"RATE_LIMITED","message":"You are being rate limited.","retry_after":2,"global":false}"#,
                    "application/json",
                ),
        )
        .expect(1)
        .mount(&server)
        .await;
    let error = client(&server)
        .patch_user_guild_settings(
            GuildKey::Me,
            &UserGuildSettingsPatch {
                muted: Some(true),
                ..UserGuildSettingsPatch::default()
            },
        )
        .await
        .expect_err("429");
    match error {
        ApiError::RateLimited { retry_after } => assert_eq!(retry_after, Duration::from_secs(2)),
        other => panic!("expected RateLimited, got {other:?}"),
    }
}

/// `PATCH /users/@me` sends only the mention preference and reads the user back
/// (`MentionPreferenceTab.tsx`, Desktop shell 14); `PATCH /users/@me/settings` sends only the
/// inactive timeout (`PushSettings.tsx`).
#[tokio::test]
async fn mention_preference_and_afk_timeout_patches() {
    let server = MockServer::start().await;
    Mock::given(method("PATCH"))
        .and(path("/api/v1/users/@me"))
        .and(header("authorization", TOKEN))
        .and(body_json(json!({"mention_flags": 1})))
        .respond_with(ok(USER_ME))
        .expect(1)
        .mount(&server)
        .await;
    Mock::given(method("PATCH"))
        .and(path("/api/v1/users/@me/settings"))
        .and(body_json(json!({"afk_timeout": 300})))
        .respond_with(ok(USER_SETTINGS))
        .expect(1)
        .mount(&server)
        .await;
    let api = client(&server);

    let me = api
        .patch_me(&UserPatch {
            mention_flags: Some(1),
            ..UserPatch::default()
        })
        .await
        .expect("mention preference");
    assert_eq!(me.mention_flags, Some(1));
    api.patch_user_settings(&UserSettingsPatch {
        afk_timeout: Some(300),
        ..UserSettingsPatch::default()
    })
    .await
    .expect("inactive timeout");
}
