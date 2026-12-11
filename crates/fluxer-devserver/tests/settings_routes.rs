//! The settings, account and data-request routes of the devserver (Settings plan, Task 6;
//! spec §5.2, §5.3, §8, §9), driven through `fluxer-api` where the client has the call (so the
//! fake accepts exactly what the client sends) and through plain `reqwest` where a refusal's
//! status, code and field are checked. Events come through the real gateway client. The
//! scenario is `settings`; its clock is the scenario's, never the system's. Nothing leaves the
//! loopback interface.

use std::path::PathBuf;
use std::time::Duration;

use fluxer_api::{ApiClient, SudoToken};
use fluxer_devserver::{DEMO_LOGIN, DEMO_PASSWORD, DevServer, totp_code};
use fluxer_gateway::{Compression, Connection, ConnectionEvent, GatewayMachine, GatewayState};
use fluxer_proto::gateway::ClientProperties;
use fluxer_proto::models::{
    BulkDeleteMyMessagesRequest, FilterScope, GuildFilterMode, HarvestStatus,
    LogoutSessionsRequest, MessageFilter, PasswordChangeRequest, Secret, SudoVerification,
    TotpDisableRequest, TotpEnableRequest, UserSettingsPatch, VoiceActivitySharingRequest,
};
use fluxer_proto::{GatewayEvent, LoginRequest, LoginResponse, RegionalFormat, Snowflake};
use reqwest::header::AUTHORIZATION;
use reqwest::{Method, StatusCode};
use secrecy::{ExposeSecret, SecretString};
use serde_json::{Value, json};
use sha2::{Digest, Sha256};
use url::Url;
use uuid::Uuid;

const STEP: Duration = Duration::from_secs(20);
const SUDO_HEADER: &str = "x-fluxer-sudo-mode-jwt";
/// `#general` of "Forked" (owned by ada in this scenario).
const GENERAL: Snowflake = Snowflake(1_554_245_923_565_993_984);
const ME: &str = "1554240000000000001";
/// RFC 6238, appendix B: the SHA-1 seed `12345678901234567890`, in Base32.
const RFC_SECRET: &str = "GEZDGNBVGY3TQOJQGEZDGNBVGY3TQOJQ";

fn fixtures() -> PathBuf {
    PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../../fixtures")
}

fn password() -> SudoVerification {
    SudoVerification::password(Secret::new(DEMO_PASSWORD))
}

struct Session {
    server: DevServer,
    api: ApiClient,
    http: reqwest::Client,
    token: String,
    gateway: Connection,
}

impl Session {
    async fn start() -> Self {
        let server = DevServer::spawn(&fixtures(), "settings");
        let anonymous = ApiClient::new(server.instance_url.clone(), Uuid::nil());
        let token = login(&anonymous).await;
        let gateway = connect(&server, &token).await;
        Self {
            api: anonymous.with_token(SecretString::from(token.clone())),
            server,
            http: reqwest::Client::new(),
            token,
            gateway,
        }
    }

    /// A JSON call with `token` as the session: the status, the headers and the body.
    async fn call_as(
        &self,
        token: &str,
        method: Method,
        path: &str,
        body: Option<Value>,
        sudo: Option<&str>,
    ) -> (StatusCode, reqwest::header::HeaderMap, Value) {
        let mut request = self
            .http
            .request(method, format!("{}api/v1{path}", self.server.instance_url))
            .header(AUTHORIZATION, token);
        if let Some(sudo) = sudo {
            request = request.header(SUDO_HEADER, sudo);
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

    async fn call(&self, method: Method, path: &str, body: Option<Value>) -> (StatusCode, Value) {
        let (status, _, body) = self.call_as(&self.token, method, path, body, None).await;
        (status, body)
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

    async fn settings_update(&mut self) -> Value {
        self.next(|event| match event {
            GatewayEvent::UserSettingsUpdate(settings) => {
                Some(serde_json::to_value(settings).ok()?)
            }
            _ => None,
        })
        .await
    }

    async fn user_update(&mut self) -> Value {
        self.next(|event| match event {
            GatewayEvent::UserUpdate(user) => Some(serde_json::to_value(user).ok()?),
            _ => None,
        })
        .await
    }

    /// Waits until the server has cut every gateway connection.
    async fn gateway_cut(&self) {
        let gateway = self.server.gateway();
        let deadline = tokio::time::Instant::now() + STEP;
        while gateway.live_connections() > 0 {
            assert!(
                tokio::time::Instant::now() < deadline,
                "the gateway was not cut"
            );
            tokio::time::sleep(Duration::from_millis(20)).await;
        }
    }
}

async fn login(anonymous: &ApiClient) -> String {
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
    session.token
}

async fn connect(server: &DevServer, token: &str) -> Connection {
    let anonymous = ApiClient::new(server.instance_url.clone(), Uuid::nil());
    let gateway_url = Url::parse(&anonymous.discover().await.unwrap().endpoints.gateway).unwrap();
    let machine = GatewayMachine::new(
        SecretString::from(token.to_owned()),
        ClientProperties::default(),
    )
    .with_seed(7)
    .with_compression(Compression::None);
    let mut gateway = Connection::connect(gateway_url, machine).await.unwrap();
    if token_works(&mut gateway).await {
        gateway
    } else {
        panic!("the gateway refused the token");
    }
}

/// Whether the gateway answers `READY` (true) or closes with 4004 (false).
async fn token_works(gateway: &mut Connection) -> bool {
    loop {
        let event = tokio::time::timeout(STEP, gateway.next())
            .await
            .expect("no gateway event in time")
            .expect("the connection stopped");
        match event {
            ConnectionEvent::Dispatch(_, GatewayEvent::Ready(_)) => return true,
            ConnectionEvent::State(GatewayState::AuthFailed) => return false,
            _ => {}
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

/// The field error of a 400 `INVALID_FORM_BODY`: its path and code.
fn field_error(body: &Value) -> (String, String) {
    assert_eq!(body["code"], "INVALID_FORM_BODY", "{body}");
    let error = &body["errors"][0];
    (
        error["path"].as_str().unwrap_or_default().to_owned(),
        error["code"].as_str().unwrap_or_default().to_owned(),
    )
}

fn hex(bytes: &[u8]) -> String {
    bytes.iter().map(|byte| format!("{byte:02x}")).collect()
}

/// The base hash the runtime sends for a snapshot: SHA-256 of its decoded bytes.
fn base_hash(snapshot: &[u8]) -> String {
    hex(&Sha256::digest(snapshot))
}

fn sudo_token(headers: &reqwest::header::HeaderMap) -> Option<String> {
    headers
        .get(SUDO_HEADER)
        .and_then(|value| value.to_str().ok())
        .map(str::to_owned)
}

#[tokio::test]
async fn settings_patch_merges_and_broadcasts() {
    let mut session = Session::start().await;
    let before = session
        .call(Method::GET, "/users/@me/settings", None)
        .await
        .1;
    assert_eq!(before["theme"], "dark");

    let answer = session
        .api
        .patch_user_settings(&UserSettingsPatch {
            developer_mode: Some(true),
            ..UserSettingsPatch::default()
        })
        .await
        .unwrap();
    let answer = serde_json::to_value(&answer).unwrap();
    assert_eq!(answer["developer_mode"], true);
    // What was not sent is kept, a member this client does not know included.
    assert_eq!(answer["locale"], before["locale"]);
    assert_eq!(answer["guild_positions"], before["guild_positions"]);
    assert_eq!(session.settings_update().await["developer_mode"], true);
    let stored = session
        .call(Method::GET, "/users/@me/settings", None)
        .await
        .1;
    assert_eq!(stored, answer);

    // The scenario's other device changes the theme.
    let script = session.server.settings_script();
    assert!(script.names().contains(&"other-device-theme".to_owned()));
    script.trigger("other-device-theme").unwrap();
    let update = session.settings_update().await;
    assert_eq!(update["theme"], "light");
    assert_eq!(update["developer_mode"], true);

    // The server refuses the next write, and only that one; nothing of it is stored.
    script.trigger("refuse-next-write").unwrap();
    let (status, body) = session
        .call(
            Method::PATCH,
            "/users/@me/settings",
            Some(json!({"theme": "coal"})),
        )
        .await;
    assert_eq!(status, StatusCode::BAD_REQUEST, "{body}");
    assert_eq!(body["code"], "INVALID_FORM_BODY");
    assert!(!body["message"].as_str().unwrap_or_default().is_empty());
    let stored = session
        .call(Method::GET, "/users/@me/settings", None)
        .await
        .1;
    assert_eq!(stored["theme"], "light");
    let (status, body) = session
        .call(
            Method::PATCH,
            "/users/@me/settings",
            Some(json!({"theme": "coal"})),
        )
        .await;
    assert_eq!(status, StatusCode::OK, "{body}");
    assert_eq!(body["theme"], "coal");
    assert!(script.trigger("no-such-step").is_err());
}

#[tokio::test]
async fn prefs_write_with_a_stale_hash_conflicts() {
    let session = Session::start().await;
    // The account has no snapshot yet: its base is zero bytes.
    let first = [0x0a, 0x00]; // `accessibility {}`
    let patch = |prefs: &str, hash: Option<String>| UserSettingsPatch {
        synced_preferences: Some(Some(prefs.to_owned())),
        synced_preferences_base_hash: hash,
        ..UserSettingsPatch::default()
    };
    let answer = session
        .api
        .patch_user_settings(&patch("CgA=", Some(base_hash(&[]))))
        .await
        .unwrap();
    assert_eq!(
        serde_json::to_value(&answer).unwrap()["synced_preferences"],
        "CgA="
    );

    // Built on the empty snapshot again: someone else wrote since.
    let (status, body) = session
        .call(
            Method::PATCH,
            "/users/@me/settings",
            Some(json!({"synced_preferences": "EgA=", "synced_preferences_base_hash": base_hash(&[]), "theme": "light"})),
        )
        .await;
    assert_eq!(status, StatusCode::CONFLICT, "{body}");
    assert_eq!(body["code"], "SYNCED_PREFERENCES_CONFLICT");
    assert_eq!(
        body["message"],
        "Your preferences changed on another device. Try again."
    );
    // Nothing of the refused write is stored.
    let stored = session
        .call(Method::GET, "/users/@me/settings", None)
        .await
        .1;
    assert_eq!(stored["synced_preferences"], "CgA=");
    assert_eq!(stored["theme"], "dark");

    // Rebuilt on the newest snapshot, it goes through.
    session
        .api
        .patch_user_settings(&patch("EgA=", Some(base_hash(&first))))
        .await
        .unwrap();
    // Without a base hash a write is unconditional, as on the server.
    session
        .api
        .patch_user_settings(&patch("CgA=", None))
        .await
        .unwrap();
    // A snapshot that is not one is refused as the server's schema refuses it.
    let (status, body) = session
        .call(
            Method::PATCH,
            "/users/@me/settings",
            Some(json!({"synced_preferences": "!!!"})),
        )
        .await;
    assert_eq!(status, StatusCode::BAD_REQUEST, "{body}");
    assert_eq!(
        field_error(&body),
        ("synced_preferences".to_owned(), "INVALID_FORMAT".to_owned())
    );
    // The empty snapshot clears it.
    let cleared = session
        .api
        .patch_user_settings(&patch("", Some(base_hash(&first))))
        .await
        .unwrap();
    assert_eq!(
        serde_json::to_value(&cleared).unwrap()["synced_preferences"],
        Value::Null
    );
    // `null`, as the original sends the empty snapshot (#1212), clears it too, with its
    // base checked the same way.
    session
        .api
        .patch_user_settings(&patch("CgA=", Some(base_hash(&[]))))
        .await
        .unwrap();
    let null = |hash: String| UserSettingsPatch {
        synced_preferences: Some(None),
        synced_preferences_base_hash: Some(hash),
        ..UserSettingsPatch::default()
    };
    let stale = session
        .api
        .patch_user_settings(&null(base_hash(&[])))
        .await
        .expect_err("a stale base");
    assert!(
        format!("{stale:?}").contains("SYNCED_PREFERENCES_CONFLICT"),
        "{stale:?}"
    );
    let cleared = session
        .api
        .patch_user_settings(&null(base_hash(&first)))
        .await
        .unwrap();
    assert_eq!(
        serde_json::to_value(&cleared).unwrap()["synced_preferences"],
        Value::Null
    );
}

#[tokio::test]
async fn password_change_needs_sudo_then_returns_a_new_token_and_kills_other_sessions() {
    let session = Session::start().await;
    let sessions = session.api.sessions().await.unwrap();
    assert_eq!(sessions.len(), 3);
    assert_eq!(sessions.iter().filter(|s| s.current).count(), 1);

    let (status, _, body) = session
        .call_as(
            &session.token,
            Method::POST,
            "/users/@me/password",
            Some(json!({"new_password": "a new passphrase"})),
            None,
        )
        .await;
    assert_eq!(status, StatusCode::FORBIDDEN, "{body}");
    assert_eq!(body["code"], "SUDO_MODE_REQUIRED");
    assert_eq!(body["methods"]["password"], true);
    // Too short, before the identity check.
    let (status, _, body) = session
        .call_as(
            &session.token,
            Method::POST,
            "/users/@me/password",
            Some(json!({"new_password": "short", "password": DEMO_PASSWORD})),
            None,
        )
        .await;
    assert_eq!(status, StatusCode::BAD_REQUEST, "{body}");
    assert_eq!(
        field_error(&body),
        (
            "new_password".to_owned(),
            "PASSWORD_LENGTH_INVALID".to_owned()
        )
    );

    let changed = session
        .api
        .change_password(&PasswordChangeRequest {
            new_password: SecretString::from("a new passphrase"),
            sudo: password(),
        })
        .await
        .unwrap();
    // The password route never hands out an identity-check token.
    assert!(changed.token.is_none());
    let new_token = changed.value.token.expose_secret().to_owned();
    assert_ne!(new_token, session.token);
    let new_hash = changed
        .value
        .auth_session_id_hash
        .expose_secret()
        .to_owned();
    session.gateway_cut().await;

    let api = session
        .api
        .with_token(SecretString::from(new_token.clone()));
    let sessions = api.sessions().await.unwrap();
    assert_eq!(sessions.len(), 1, "every other session ended");
    assert!(sessions[0].current);
    assert_eq!(sessions[0].id_hash, new_hash);

    // The identity check now wants the new password.
    let (status, _, body) = session
        .call_as(
            &new_token,
            Method::POST,
            "/users/@me/recovery-kit",
            Some(json!({"password": DEMO_PASSWORD})),
            None,
        )
        .await;
    assert_eq!(status, StatusCode::BAD_REQUEST, "{body}");
    assert_eq!(
        field_error(&body),
        ("password".to_owned(), "INVALID_PASSWORD".to_owned())
    );
    let (status, _, body) = session
        .call_as(
            &new_token,
            Method::POST,
            "/users/@me/recovery-kit",
            Some(json!({"password": "a new passphrase"})),
            None,
        )
        .await;
    assert_eq!(status, StatusCode::OK, "{body}");
    let me = api.me().await.unwrap();
    assert!(me.password_last_changed_at.is_some());
}

#[tokio::test]
async fn old_token_is_refused_after_the_change() {
    let session = Session::start().await;
    let changed = session
        .api
        .change_password(&PasswordChangeRequest {
            new_password: SecretString::from("a new passphrase"),
            sudo: password(),
        })
        .await
        .unwrap();
    let new_token = changed.value.token.expose_secret().to_owned();

    let (status, _, _) = session
        .call_as(&session.token, Method::GET, "/users/@me", None, None)
        .await;
    assert_eq!(status, StatusCode::UNAUTHORIZED);
    let (status, _, me) = session
        .call_as(&new_token, Method::GET, "/users/@me", None, None)
        .await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(me["id"], ME);

    // The gateway too: the old token is closed with 4004, the new one identifies.
    let anonymous = ApiClient::new(session.server.instance_url.clone(), Uuid::nil());
    let gateway_url = Url::parse(&anonymous.discover().await.unwrap().endpoints.gateway).unwrap();
    let machine = GatewayMachine::new(
        SecretString::from(session.token.clone()),
        ClientProperties::default(),
    )
    .with_compression(Compression::None);
    let mut old = Connection::connect(gateway_url, machine).await.unwrap();
    assert!(!token_works(&mut old).await);
    let _new = connect(&session.server, &new_token).await;
    // Signing in again is a session of its own (#1547), signed in as the account.
    let again = login(&anonymous).await;
    assert_ne!(again, new_token);
    let (status, _, me) = session
        .call_as(&again, Method::GET, "/users/@me", None, None)
        .await;
    assert_eq!((status, me["id"].clone()), (StatusCode::OK, json!(ME)));
}

#[tokio::test]
async fn recovery_kit_is_deleted_by_a_password_change() {
    let session = Session::start().await;
    let status = session.api.recovery_kit_status().await.unwrap();
    assert!(!status.has_recovery_kit);
    assert!(status.created_at.is_none());

    let (code, _, body) = session
        .call_as(
            &session.token,
            Method::POST,
            "/users/@me/recovery-kit",
            Some(json!({})),
            None,
        )
        .await;
    assert_eq!(code, StatusCode::FORBIDDEN, "{body}");
    let kit = session.api.create_recovery_kit(&password()).await.unwrap();
    assert!(kit.token.is_some(), "the identity check's token comes back");
    let key = kit.value.recovery_key.expose_secret().to_owned();
    // 32 characters in groups of four.
    assert_eq!(key.split('-').count(), 8, "{}", key.len());
    assert!(key.split('-').all(|group| group.len() == 4));
    let status = session.api.recovery_kit_status().await.unwrap();
    assert!(status.has_recovery_kit);
    assert_eq!(status.created_at, Some(kit.value.created_at));

    let api = session.api.with_sudo_token(kit.token.expect("token"));
    let again = api
        .create_recovery_kit(&SudoVerification::default())
        .await
        .unwrap();
    assert_ne!(again.value.recovery_key.expose_secret(), key, "a new key");

    let changed = session
        .api
        .change_password(&PasswordChangeRequest {
            new_password: SecretString::from("a new passphrase"),
            sudo: password(),
        })
        .await
        .unwrap();
    let api = session.api.with_token(SecretString::from(
        changed.value.token.expose_secret().to_owned(),
    ));
    let status = api.recovery_kit_status().await.unwrap();
    assert!(!status.has_recovery_kit);
}

#[tokio::test]
async fn totp_enable_checks_the_code_against_the_secret() {
    // RFC 6238, appendix B, at T = 59 s: 94287082, whose last six digits the server compares.
    assert_eq!(totp_code(RFC_SECRET, 59_000).as_deref(), Some("287082"));
    assert_eq!(
        totp_code(RFC_SECRET, 1_111_111_109_000).as_deref(),
        Some("081804")
    );
    assert_eq!(
        totp_code(RFC_SECRET, 1_234_567_890_000).as_deref(),
        Some("005924")
    );
    assert_eq!(
        totp_code(RFC_SECRET, 2_000_000_000_000).as_deref(),
        Some("279037")
    );
    assert_eq!(totp_code("not base32!", 59_000), None);

    let mut session = Session::start().await;
    let script = session.server.settings_script();
    script.set_clock_ms(1_111_111_109_000);
    let enable = |code: &str| TotpEnableRequest {
        secret: SecretString::from(RFC_SECRET),
        code: SecretString::from(code.to_owned()),
        sudo: password(),
    };
    // A wrong code is refused before the identity check, as the server does.
    let (status, _, body) = session
        .call_as(
            &session.token,
            Method::POST,
            "/users/@me/mfa/totp/enable",
            Some(json!({"secret": RFC_SECRET, "code": "000000"})),
            None,
        )
        .await;
    assert_eq!(status, StatusCode::BAD_REQUEST, "{body}");
    assert_eq!(
        field_error(&body),
        ("code".to_owned(), "INVALID_CODE".to_owned())
    );
    // One step either side is accepted, two are not.
    let two_steps_ago = totp_code(RFC_SECRET, 1_111_111_109_000 - 60_000).unwrap();
    let (status, _, body) = session
        .call_as(
            &session.token,
            Method::POST,
            "/users/@me/mfa/totp/enable",
            Some(json!({"secret": RFC_SECRET, "code": two_steps_ago, "password": DEMO_PASSWORD})),
            None,
        )
        .await;
    assert_eq!(status, StatusCode::BAD_REQUEST, "{body}");
    // The right code, without the identity check.
    let (status, _, body) = session
        .call_as(
            &session.token,
            Method::POST,
            "/users/@me/mfa/totp/enable",
            Some(json!({"secret": RFC_SECRET, "code": "081804"})),
            None,
        )
        .await;
    assert_eq!(status, StatusCode::FORBIDDEN, "{body}");
    assert_eq!(body["code"], "SUDO_MODE_REQUIRED");

    let one_step_ago = totp_code(RFC_SECRET, 1_111_111_109_000 - 30_000).unwrap();
    let enabled = session
        .api
        .enable_totp(&enable(&one_step_ago))
        .await
        .unwrap();
    assert!(enabled.token.is_some());
    let codes = &enabled.value.backup_codes;
    assert_eq!(codes.len(), 10);
    for code in codes {
        let code = code.code.expose_secret();
        let (left, right) = code.split_once('-').expect("xxxx-xxxx");
        assert_eq!((left.len(), right.len()), (4, 4), "{code}");
        assert!(
            code.chars()
                .all(|c| c == '-' || c.is_ascii_lowercase() || c.is_ascii_digit())
        );
    }
    let user = session.user_update().await;
    assert_eq!(user["mfa_enabled"], true);
    assert!(
        user["authenticator_types"]
            .as_array()
            .unwrap()
            .contains(&json!(0))
    );

    // Already on.
    let (status, _, body) = session
        .call_as(
            &session.token,
            Method::POST,
            "/users/@me/mfa/totp/enable",
            Some(json!({"secret": RFC_SECRET, "code": "081804", "password": DEMO_PASSWORD})),
            None,
        )
        .await;
    assert_eq!(status, StatusCode::FORBIDDEN, "{body}");
    assert_eq!(
        body["methods"]["totp"], true,
        "the password no longer counts"
    );
    let (status, _, body) = session
        .call_as(
            &session.token,
            Method::POST,
            "/users/@me/mfa/totp/enable",
            Some(json!({"secret": RFC_SECRET, "code": "081804", "mfa_method": "totp", "mfa_code": "081804"})),
            None,
        )
        .await;
    assert_eq!(status, StatusCode::BAD_REQUEST, "{body}");
    assert_eq!(body["code"], "TWO_FA_ALREADY_ENABLED");

    // The identity check now takes the authenticator's code at the scenario's time.
    script.advance_clock(Duration::from_secs(300));
    let now = totp_code(RFC_SECRET, script.clock_ms()).unwrap();
    let (status, headers, body) = session
        .call_as(
            &session.token,
            Method::POST,
            "/users/@me/mfa/backup-codes",
            Some(json!({"regenerate": true, "mfa_method": "totp", "mfa_code": now})),
            None,
        )
        .await;
    assert_eq!(status, StatusCode::OK, "{body}");
    assert!(sudo_token(&headers).is_some());
    assert_eq!(body["backup_codes"].as_array().unwrap().len(), 10);
    assert_ne!(
        body["backup_codes"][0]["code"].as_str(),
        Some(codes[0].code.expose_secret())
    );
}

#[tokio::test]
async fn totp_disable_accepts_a_backup_code() {
    let mut session = Session::start().await;
    let script = session.server.settings_script();
    let code = totp_code(RFC_SECRET, script.clock_ms()).unwrap();
    let enabled = session
        .api
        .enable_totp(&TotpEnableRequest {
            secret: SecretString::from(RFC_SECRET),
            code: SecretString::from(code),
            sudo: password(),
        })
        .await
        .unwrap();
    let _ = session.user_update().await;
    let backup = enabled.value.backup_codes[3]
        .code
        .expose_secret()
        .to_owned();

    // A code that is neither.
    let (status, _, body) = session
        .call_as(
            &session.token,
            Method::POST,
            "/users/@me/mfa/totp/disable",
            Some(json!({"code": "123123"})),
            None,
        )
        .await;
    assert_eq!(status, StatusCode::BAD_REQUEST, "{body}");

    let disabled = session
        .api
        .disable_totp(&TotpDisableRequest {
            code: SecretString::from(backup.clone()),
            sudo: SudoVerification::default(),
        })
        .await
        .unwrap();
    assert!(disabled.token.is_some());
    let user = session.user_update().await;
    assert_eq!(user["mfa_enabled"], false);
    // An empty list is left out of the typed user.
    assert!(
        !user["authenticator_types"]
            .as_array()
            .is_some_and(|types| types.contains(&json!(0)))
    );

    // Off: the password answers the identity check again, and disabling twice is refused.
    let (status, _, body) = session
        .call_as(
            &session.token,
            Method::POST,
            "/users/@me/mfa/totp/disable",
            Some(json!({"code": backup, "password": DEMO_PASSWORD})),
            None,
        )
        .await;
    assert_eq!(status, StatusCode::BAD_REQUEST, "{body}");
    assert_eq!(body["code"], "TWO_FACTOR_REQUIRED");
}

#[tokio::test]
async fn sessions_list_and_logout() {
    let session = Session::start().await;
    let sessions = session.api.sessions().await.unwrap();
    let others: Vec<String> = sessions
        .iter()
        .filter(|s| !s.current)
        .map(|s| s.id_hash.clone())
        .collect();
    assert_eq!(others.len(), 2);

    let (status, _, body) = session
        .call_as(
            &session.token,
            Method::POST,
            "/auth/sessions/logout",
            Some(json!({"session_id_hashes": [others[0]]})),
            None,
        )
        .await;
    assert_eq!(status, StatusCode::FORBIDDEN, "{body}");
    let too_many: Vec<String> = (0..101).map(|i| format!("hash-{i}")).collect();
    let (status, _, body) = session
        .call_as(
            &session.token,
            Method::POST,
            "/auth/sessions/logout",
            Some(json!({"session_id_hashes": too_many, "password": DEMO_PASSWORD})),
            None,
        )
        .await;
    assert_eq!(status, StatusCode::BAD_REQUEST, "{body}");

    let out = session
        .api
        .logout_sessions(&LogoutSessionsRequest {
            session_id_hashes: vec![others[0].clone()],
            sudo: password(),
        })
        .await
        .unwrap();
    let left = session.api.sessions().await.unwrap();
    assert_eq!(left.len(), 2);
    assert!(left.iter().all(|s| s.id_hash != others[0]));

    let api = session.api.with_sudo_token(out.token.expect("token"));
    api.logout_sessions(&LogoutSessionsRequest {
        session_id_hashes: vec![others[1].clone()],
        sudo: SudoVerification::default(),
    })
    .await
    .unwrap();
    let left = session.api.sessions().await.unwrap();
    assert_eq!(left.len(), 1);
    assert!(left[0].current);
    // The current session goes on.
    session.api.me().await.unwrap();
}

#[tokio::test]
async fn delete_account_refused_for_an_owner() {
    // Ada owns "Forked": this account owns nothing yet. A community it creates is its own.
    let owner = Session::start().await;
    let (status, created) = owner
        .call(Method::POST, "/guilds", Some(json!({"name": "Mine"})))
        .await;
    assert!(status.is_success(), "{created}");
    let (status, _, body) = owner
        .call_as(
            &owner.token,
            Method::POST,
            "/users/@me/delete",
            Some(json!({})),
            None,
        )
        .await;
    assert_eq!(
        status,
        StatusCode::FORBIDDEN,
        "the identity check comes first: {body}"
    );
    let (status, _, body) = owner
        .call_as(
            &owner.token,
            Method::POST,
            "/users/@me/delete",
            Some(json!({"password": DEMO_PASSWORD})),
            None,
        )
        .await;
    assert_eq!(status, StatusCode::BAD_REQUEST, "{body}");
    assert_eq!(body["code"], "USER_OWNS_GUILDS");
    assert_eq!(body["message"], "This user owns communities.");
    // Refused: the account and its sessions are untouched.
    owner.api.me().await.unwrap();

    // Without a community of its own, the fork answers an empty 204 and ends every session.
    let session = Session::start().await;
    let deleted = session.api.delete_account(&password()).await.unwrap();
    assert!(deleted.value.pending_deletion_at.is_none());
    assert!(deleted.token.is_some());
    session.gateway_cut().await;
    let (status, _, _) = session
        .call_as(&session.token, Method::GET, "/users/@me", None, None)
        .await;
    assert_eq!(status, StatusCode::UNAUTHORIZED);
}

#[tokio::test]
async fn disable_account_ends_every_session() {
    let session = Session::start().await;
    let (status, _, _) = session
        .call_as(
            &session.token,
            Method::POST,
            "/users/@me/disable",
            Some(json!({})),
            None,
        )
        .await;
    assert_eq!(status, StatusCode::FORBIDDEN);
    let disabled = session.api.disable_account(&password()).await.unwrap();
    assert!(disabled.token.is_none(), "disable hands out no token");
    session.gateway_cut().await;
    let (status, _, _) = session
        .call_as(&session.token, Method::GET, "/users/@me", None, None)
        .await;
    assert_eq!(status, StatusCode::UNAUTHORIZED);
    // Signing in again works, with a new session.
    let anonymous = ApiClient::new(session.server.instance_url.clone(), Uuid::nil());
    let token = login(&anonymous).await;
    assert_ne!(token, session.token);
    let (status, _, _) = session
        .call_as(&token, Method::GET, "/users/@me", None, None)
        .await;
    assert_eq!(status, StatusCode::OK);
}

#[tokio::test]
async fn voice_activity_cooldown() {
    let mut session = Session::start().await;
    let script = session.server.settings_script();
    let user = session
        .api
        .set_voice_activity_sharing(&VoiceActivitySharingRequest {
            share_voice_activity: false,
        })
        .await
        .unwrap();
    let changed_at = user
        .last_voice_activity_sharing_change_at
        .expect("the change is dated");
    assert_eq!(
        u64::try_from(changed_at.unix_millis()).unwrap(),
        script.clock_ms(),
        "dated with the scenario's clock"
    );
    assert_eq!(
        session.settings_update().await["default_share_voice_activity"],
        false
    );
    let me = session.api.me().await.unwrap();
    assert_eq!(me.last_voice_activity_sharing_change_at, Some(changed_at));

    script.advance_clock(Duration::from_secs(23 * 3600));
    let (status, body) = session
        .call(
            Method::PUT,
            "/users/@me/settings/voice-activity-sharing",
            Some(json!({"share_voice_activity": true})),
        )
        .await;
    assert_eq!(status, StatusCode::BAD_REQUEST, "{body}");
    assert_eq!(
        field_error(&body),
        (
            "share_voice_activity".to_owned(),
            "VOICE_ACTIVITY_SHARING_ON_COOLDOWN".to_owned()
        )
    );
    // The fork sends no `retry_after`: the client counts from the user's member.
    assert!(body.get("retry_after").is_none(), "{body}");
    assert!(body["errors"][0].get("retry_after").is_none(), "{body}");
    assert!(
        body["errors"][0]["message"]
            .as_str()
            .unwrap()
            .contains("3600 seconds"),
        "{body}"
    );

    script.advance_clock(Duration::from_secs(3600));
    let user = session
        .api
        .set_voice_activity_sharing(&VoiceActivitySharingRequest {
            share_voice_activity: true,
        })
        .await
        .unwrap();
    assert!(user.last_voice_activity_sharing_change_at > Some(changed_at));
}

#[tokio::test]
async fn harvest_goes_pending_processing_completed() {
    let session = Session::start().await;
    let script = session.server.settings_script();
    assert_eq!(session.api.latest_harvest().await.unwrap(), None);

    let created = session.api.request_harvest().await.unwrap();
    assert_eq!(created.status, HarvestStatus::Pending);
    assert_eq!(
        u64::try_from(created.created_at.unix_millis()).unwrap(),
        script.clock_ms()
    );
    let latest = session.api.latest_harvest().await.unwrap().unwrap();
    assert_eq!(latest.harvest_id, created.harvest_id);
    assert_eq!(latest.status, HarvestStatus::Pending);
    let id = created.harvest_id;
    let (status, body) = session
        .call(
            Method::GET,
            &format!("/users/@me/harvest/{id}/download"),
            None,
        )
        .await;
    assert_eq!(status, StatusCode::BAD_REQUEST, "{body}");
    assert_eq!(body["code"], "HARVEST_NOT_READY");

    script.trigger("harvest-processing").unwrap();
    let latest = session.api.latest_harvest().await.unwrap().unwrap();
    assert_eq!(latest.status, HarvestStatus::Processing);
    assert!(latest.started_at.is_some());
    assert!(latest.progress_percent > 0.0);

    script.trigger("harvest-completes").unwrap();
    let latest = session.api.latest_harvest().await.unwrap().unwrap();
    assert_eq!(latest.status, HarvestStatus::Completed);
    assert!(latest.completed_at.is_some());
    assert!(latest.file_size.is_some());
    let (status, by_id) = session
        .call(Method::GET, &format!("/users/@me/harvest/{id}"), None)
        .await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(by_id["status"], "completed");
    let download = session.api.harvest_download(id).await.unwrap();
    assert!(
        download
            .download_url
            .expose_secret()
            .starts_with(session.server.instance_url.as_str())
    );
    assert_eq!(
        download.expires_at.unix_millis() - i64::try_from(script.clock_ms()).unwrap(),
        7 * 24 * 3600 * 1000
    );

    let (status, body) = session
        .call(Method::GET, "/users/@me/harvest/1/download", None)
        .await;
    assert_eq!(status, StatusCode::NOT_FOUND, "{body}");
    assert_eq!(body["code"], "UNKNOWN_HARVEST");

    // A filtered export is a new, pending one.
    let filtered = session
        .api
        .request_filtered_harvest(&MessageFilter {
            scope: FilterScope::Selected,
            include_dms: true,
            include_dms_closed: false,
            include_group_dms: true,
            include_guilds: false,
            guild_filter_mode: GuildFilterMode::Exclude,
            excluded_guild_ids: Vec::new(),
            included_guild_ids: Vec::new(),
            start_date: None,
            end_date: None,
        })
        .await
        .unwrap();
    assert_ne!(filtered.harvest_id, id);
    let latest = session.api.latest_harvest().await.unwrap().unwrap();
    assert_eq!(latest.harvest_id, filtered.harvest_id);
    assert_eq!(latest.status, HarvestStatus::Pending);
}

#[tokio::test]
async fn bulk_delete_removes_the_filtered_messages_and_sends_events() {
    let mut session = Session::start().await;
    let page = |body: &Value| -> Vec<(String, String)> {
        body.as_array()
            .unwrap()
            .iter()
            .map(|m| {
                (
                    m["id"].as_str().unwrap().to_owned(),
                    m["author"]["id"].as_str().unwrap_or_default().to_owned(),
                )
            })
            .collect()
    };
    let history = page(
        &session
            .call(
                Method::GET,
                &format!("/channels/{GENERAL}/messages?limit=100"),
                None,
            )
            .await
            .1,
    );
    let mine: Vec<&String> = history
        .iter()
        .filter(|(_, author)| author == ME)
        .map(|(id, _)| id)
        .collect();
    let theirs = history.len() - mine.len();
    assert!(!mine.is_empty() && theirs > 0, "the history mixes authors");

    let filter = MessageFilter {
        scope: FilterScope::Selected,
        include_dms: false,
        include_dms_closed: false,
        include_group_dms: false,
        include_guilds: true,
        guild_filter_mode: GuildFilterMode::Exclude,
        excluded_guild_ids: Vec::new(),
        included_guild_ids: Vec::new(),
        start_date: None,
        end_date: None,
    };
    let body = serde_json::to_value(BulkDeleteMyMessagesRequest {
        filter: filter.clone(),
        sudo: SudoVerification::default(),
    })
    .unwrap();
    let (status, _, refused) = session
        .call_as(
            &session.token,
            Method::POST,
            "/users/@me/messages/bulk-delete-mine",
            Some(body),
            None,
        )
        .await;
    assert_eq!(status, StatusCode::FORBIDDEN, "{refused}");

    // Only the guild the filter includes, and nothing of a guild it excludes.
    let excluded = session
        .api
        .bulk_delete_my_messages(&BulkDeleteMyMessagesRequest {
            filter: MessageFilter {
                guild_filter_mode: GuildFilterMode::IncludeOnly,
                included_guild_ids: vec![Snowflake(1)],
                ..filter.clone()
            },
            sudo: password(),
        })
        .await
        .unwrap();
    let after = page(
        &session
            .call(
                Method::GET,
                &format!("/channels/{GENERAL}/messages?limit=100"),
                None,
            )
            .await
            .1,
    );
    assert_eq!(
        after.len(),
        history.len(),
        "another guild only: nothing here"
    );

    session
        .api
        .with_sudo_token(excluded.token.unwrap_or_else(|| SudoToken::new("none")))
        .bulk_delete_my_messages(&BulkDeleteMyMessagesRequest {
            filter,
            sudo: password(),
        })
        .await
        .unwrap();
    let (channel, ids) = session
        .next(|event| match event {
            GatewayEvent::MessageDeleteBulk {
                channel_id, ids, ..
            } if channel_id == GENERAL => Some((channel_id, ids)),
            _ => None,
        })
        .await;
    assert_eq!(channel, GENERAL);
    let deleted: Vec<String> = ids.iter().map(ToString::to_string).collect();
    for id in &mine {
        assert!(deleted.contains(id), "{id} is one of mine");
    }
    let after = page(
        &session
            .call(
                Method::GET,
                &format!("/channels/{GENERAL}/messages?limit=100"),
                None,
            )
            .await
            .1,
    );
    assert!(after.iter().all(|(_, author)| author != ME));
    assert_eq!(after.len(), theirs, "other people's messages stay");
}

#[tokio::test]
async fn flags_are_normalised_as_the_server_does() {
    let session = Session::start().await;
    // `UserAccountSettingsService.ts:431-455`, row by row.
    let calls = [
        (8 | 1, 8),
        (8 | 32 | 2, 8 | 32),
        (16 | 2 | 32, 16 | 32),
        (8 | 16, 8),
        (4 | 1, 4 | 1),
        (32 | 1, 32 | 1),
        (2 | 1, 3),
    ];
    for (sent, stored) in calls {
        let (status, body) = session
            .call(
                Method::PATCH,
                "/users/@me/settings",
                Some(json!({"incoming_call_flags": sent})),
            )
            .await;
        assert_eq!(status, StatusCode::OK, "{body}");
        assert_eq!(body["incoming_call_flags"], stored, "calls {sent}");
    }
    let group_adds = [
        (8 | 1, 8),
        (16 | 1, 16),
        (4 | 2, 4),
        (8 | 16 | 4, 8),
        (16 | 4, 16),
        (2 | 1, 3),
    ];
    for (sent, stored) in group_adds {
        let (status, body) = session
            .call(
                Method::PATCH,
                "/users/@me/settings",
                Some(json!({"group_dm_add_permission_flags": sent})),
            )
            .await;
        assert_eq!(status, StatusCode::OK, "{body}");
        assert_eq!(
            body["group_dm_add_permission_flags"], stored,
            "group adds {sent}"
        );
    }
    // Friend sources are stored as sent.
    let (_, body) = session
        .call(
            Method::PATCH,
            "/users/@me/settings",
            Some(json!({"friend_source_flags": 4 | 1})),
        )
        .await;
    assert_eq!(body["friend_source_flags"], 5);
}

/// i18n Task 5 (#1240): the interface language and the regional format are stored, answered
/// and broadcast like every member, through the client's own patch.
#[tokio::test]
async fn settings_patch_echoes_locale_and_regional_format() {
    let mut session = Session::start().await;
    let before = session
        .call(Method::GET, "/users/@me/settings", None)
        .await
        .1;
    for (format, wire) in [
        (RegionalFormat::Tag("fr-CA".to_owned()), json!("fr-CA")),
        (RegionalFormat::System, json!("system")),
        (RegionalFormat::SameAsLanguage, Value::Null),
    ] {
        let answer = session
            .api
            .patch_user_settings(&UserSettingsPatch {
                locale: Some("fr".to_owned()),
                regional_format: Some(format.clone()),
                ..UserSettingsPatch::default()
            })
            .await
            .unwrap();
        assert_eq!(answer.locale(), Some("fr"));
        assert_eq!(answer.regional_format(), format);
        let answer = serde_json::to_value(&answer).unwrap();
        assert_eq!(answer["regional_format"], wire);
        // What was not sent is kept.
        assert_eq!(answer["theme"], before["theme"]);
        let update = session.settings_update().await;
        assert_eq!(update["locale"], "fr");
        assert_eq!(update["regional_format"], wire);
        let stored = session
            .call(Method::GET, "/users/@me/settings", None)
            .await
            .1;
        assert_eq!(stored, answer);
    }
}

/// A `regional_format` the server's pattern refuses is 400 `INVALID_FORMAT` on the member,
/// and nothing is stored (`LocaleSchema.ts:61-63`; `UserSettingsValidation.test.ts:58-60`).
#[tokio::test]
async fn a_bad_regional_format_is_refused() {
    let session = Session::start().await;
    let before = session
        .call(Method::GET, "/users/@me/settings", None)
        .await
        .1;
    for bad in [
        json!("de"),
        json!("de-de"),
        json!("System"),
        json!("fr-CAN"),
        json!(42),
    ] {
        let (status, body) = session
            .call(
                Method::PATCH,
                "/users/@me/settings",
                Some(json!({"regional_format": bad, "theme": "light"})),
            )
            .await;
        assert_eq!(status, StatusCode::BAD_REQUEST, "{bad}: {body}");
        assert_eq!(
            field_error(&body),
            ("regional_format".to_owned(), "INVALID_FORMAT".to_owned()),
            "{bad}"
        );
    }
    let after = session
        .call(Method::GET, "/users/@me/settings", None)
        .await
        .1;
    assert_eq!(after, before);
    // The patterns it accepts go through.
    for good in ["es-419", "de-DE", "system"] {
        let (status, body) = session
            .call(
                Method::PATCH,
                "/users/@me/settings",
                Some(json!({ "regional_format": good })),
            )
            .await;
        assert_eq!(status, StatusCode::OK, "{good}: {body}");
        assert_eq!(body["regional_format"], good);
    }
}
