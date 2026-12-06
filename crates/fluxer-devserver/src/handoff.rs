//! Browser sign-in (#1534): the desktop hand-off of the server's `AuthController.ts` and
//! `DesktopHandoffService.ts`, both sides, so the client's "Sign in with your browser" runs end
//! to end offline.
//!
//! - The app's side, without a token: `POST /api/v1/auth/handoff/initiate` (a code of the
//!   server's alphabet, `expires_at` 5 minutes on, a poll secret, `return_method` `code`),
//!   `POST /api/v1/auth/handoff/{code}/status` with `{poll_secret}` (`pending`, `denied`,
//!   `expired`, or `completed` with the session, handed out once; a wrong secret reads
//!   `pending`, as on the server) and `DELETE /api/v1/auth/handoff/{code}` with
//!   `{poll_secret}` (204; a wrong secret is `INVALID_HANDOFF_CODE`).
//! - The browser's side, with the browser's session token: `POST /api/v1/auth/handoff/complete`
//!   `{code, user_id, return_method}` (204; the session handed to the app is that persona's
//!   login answer) and `POST /api/v1/auth/handoff/{code}/deny` (204).
//! - `GET /login?handoff=1&code=…` is a bare page with "Sign in" and "Deny" buttons that call
//!   the browser's side as the first persona: a person running `--devserver` can approve by
//!   hand. Tests call the REST routes as the web app does.
//! - The login `passkey` / `demo` answers a second-factor challenge whose only method is
//!   `webauthn`, so the client's offer of the browser shows.

use std::collections::HashMap;
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, Mutex, PoisonError};
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

use axum::extract::{Path, Query, State};
use axum::http::{HeaderMap, StatusCode};
use axum::response::{Html, IntoResponse, Response};
use axum::routing::{get, post};
use axum::{Json, Router};
use fluxer_proto::models::{HANDOFF_CODE_ALPHABET, format_handoff_code, parse_handoff_code};
use serde::Deserialize;
use serde_json::{Value, json};

use crate::http::{authorize_persona, error};
use crate::scenario::World;

/// How long a hand-off lives (`DesktopHandoffService.ts`: 5 minutes).
pub(crate) const LIFETIME: Duration = Duration::from_secs(5 * 60);

/// The login whose second factor is a passkey only (with the demo password).
pub const PASSKEY_LOGIN: &str = "passkey";

/// The `passkey` login's answer: a challenge this client cannot answer.
pub(crate) fn passkey_challenge() -> Value {
    json!({
        "mfa": true,
        "ticket": "dev-passkey-ticket",
        "allowed_methods": ["webauthn"],
        "totp": false,
        "webauthn": true,
        "backup_codes": false,
    })
}

enum Phase {
    Pending,
    Denied,
    /// The session the browser handed over, until the app collects it.
    Completed(Value),
}

struct Handoff {
    secret: String,
    started: Instant,
    state: Phase,
}

/// The hand-offs of a running server.
#[derive(Default)]
pub(crate) struct HandoffServer {
    handoffs: Mutex<HashMap<String, Handoff>>,
    serial: AtomicU64,
}

impl std::fmt::Debug for HandoffServer {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("HandoffServer")
            .field("handoffs", &self.lock().len())
            .finish_non_exhaustive()
    }
}

impl HandoffServer {
    fn lock(&self) -> std::sync::MutexGuard<'_, HashMap<String, Handoff>> {
        self.handoffs.lock().unwrap_or_else(PoisonError::into_inner)
    }

    /// A new code and poll secret, distinct per server run (a counter mixed with the time).
    fn start(&self) -> (String, String) {
        let serial = self.serial.fetch_add(1, Ordering::Relaxed);
        let nanos = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .map_or(0, |since| since.as_nanos());
        let mut seed = (nanos as u64) ^ serial.wrapping_mul(0x9E37_79B9_7F4A_7C15);
        let alphabet: Vec<char> = HANDOFF_CODE_ALPHABET.chars().collect();
        let mut code = String::new();
        for _ in 0..12 {
            seed = seed.wrapping_mul(6_364_136_223_846_793_005).wrapping_add(1);
            code.push(alphabet[(seed >> 33) as usize % alphabet.len()]);
        }
        let secret = format!("devpoll{serial}x{:016x}", seed.rotate_left(17));
        self.lock().insert(
            code.clone(),
            Handoff {
                secret: secret.clone(),
                started: Instant::now(),
                state: Phase::Pending,
            },
        );
        (code, secret)
    }
}

pub(crate) fn routes() -> Router<Arc<World>> {
    Router::new()
        .route("/api/v1/auth/handoff/initiate", post(initiate))
        .route("/api/v1/auth/handoff/complete", post(complete))
        .route("/api/v1/auth/handoff/{code}/status", post(status))
        .route("/api/v1/auth/handoff/{code}/deny", post(deny))
        .route("/api/v1/auth/handoff/{code}", axum::routing::delete(cancel))
        .route("/login", get(page))
}

fn invalid_code() -> Response {
    error(
        StatusCode::BAD_REQUEST,
        "INVALID_HANDOFF_CODE",
        "Invalid handoff code",
    )
}

/// `POST /auth/handoff/initiate`.
async fn initiate(State(world): State<Arc<World>>) -> Response {
    let (code, secret) = world.handoffs.start();
    let expires = SystemTime::now() + LIFETIME;
    let millis = expires.duration_since(UNIX_EPOCH).map_or(0, |since| {
        i64::try_from(since.as_millis()).unwrap_or(i64::MAX)
    });
    let expires_at = fluxer_proto::Timestamp::from_unix_millis(millis)
        .map(|at| at.to_string())
        .unwrap_or_default();
    Json(json!({
        "code": format_handoff_code(&code),
        "expires_at": expires_at,
        "poll_secret": secret,
        "return_method": "code",
    }))
    .into_response()
}

#[derive(Deserialize)]
struct SecretBody {
    poll_secret: String,
}

/// `POST /auth/handoff/{code}/status`.
async fn status(
    State(world): State<Arc<World>>,
    Path(code): Path<String>,
    Json(body): Json<SecretBody>,
) -> Response {
    let Some(code) = parse_handoff_code(&code) else {
        return invalid_code();
    };
    let mut handoffs = world.handoffs.lock();
    let Some(handoff) = handoffs.get(&code) else {
        return Json(json!({"status": "expired"})).into_response();
    };
    if handoff.started.elapsed() >= LIFETIME {
        handoffs.remove(&code);
        return Json(json!({"status": "expired"})).into_response();
    }
    if handoff.secret != body.poll_secret {
        return Json(json!({"status": "pending"})).into_response();
    }
    match &handoff.state {
        Phase::Pending => Json(json!({"status": "pending"})).into_response(),
        Phase::Denied => Json(json!({"status": "denied"})).into_response(),
        Phase::Completed(_) => {
            let Some(Handoff {
                state: Phase::Completed(session),
                ..
            }) = handoffs.remove(&code)
            else {
                return Json(json!({"status": "expired"})).into_response();
            };
            let mut answer = session;
            answer["status"] = json!("completed");
            Json(answer).into_response()
        }
    }
}

/// `DELETE /auth/handoff/{code}`.
async fn cancel(
    State(world): State<Arc<World>>,
    Path(code): Path<String>,
    Json(body): Json<SecretBody>,
) -> Response {
    let Some(code) = parse_handoff_code(&code) else {
        return invalid_code();
    };
    let mut handoffs = world.handoffs.lock();
    match handoffs.get(&code) {
        Some(handoff) if handoff.secret == body.poll_secret => {
            handoffs.remove(&code);
            StatusCode::NO_CONTENT.into_response()
        }
        _ => invalid_code(),
    }
}

#[derive(Deserialize)]
struct CompleteBody {
    code: String,
    user_id: String,
    #[serde(default)]
    return_method: Option<String>,
}

/// `POST /auth/handoff/complete`: the browser, signed in, approves.
async fn complete(
    State(world): State<Arc<World>>,
    headers: HeaderMap,
    Json(body): Json<CompleteBody>,
) -> Response {
    let persona = match authorize_persona(&world, &headers) {
        Ok(persona) => persona,
        Err(response) => return response,
    };
    let Some(code) = parse_handoff_code(&body.code) else {
        return invalid_code();
    };
    // No return link was ever registered here: the deep link method is refused, as the
    // server refuses it for a hand-off without a `return_uri`.
    if body.return_method.as_deref() == Some("deep_link") {
        return invalid_code();
    }
    // The app gets a session of its own, as on the server: the browser's logout must not
    // end it (#1547).
    let session = world.password_login_answer(persona);
    if session["user_id"].as_str() != Some(body.user_id.as_str()) {
        return error(
            StatusCode::UNAUTHORIZED,
            "UNAUTHORIZED",
            "The session does not belong to that user",
        );
    }
    let mut handoffs = world.handoffs.lock();
    match handoffs.get_mut(&code) {
        Some(handoff)
            if handoff.started.elapsed() < LIFETIME && matches!(handoff.state, Phase::Pending) =>
        {
            handoff.state = Phase::Completed(session);
            StatusCode::NO_CONTENT.into_response()
        }
        _ => invalid_code(),
    }
}

/// `POST /auth/handoff/{code}/deny`.
async fn deny(State(world): State<Arc<World>>, Path(code): Path<String>) -> Response {
    let Some(code) = parse_handoff_code(&code) else {
        return invalid_code();
    };
    let mut handoffs = world.handoffs.lock();
    match handoffs.get_mut(&code) {
        Some(handoff) if matches!(handoff.state, Phase::Pending) => {
            handoff.state = Phase::Denied;
            StatusCode::NO_CONTENT.into_response()
        }
        _ => invalid_code(),
    }
}

#[derive(Deserialize)]
struct PageQuery {
    #[serde(default)]
    code: Option<String>,
}

/// `GET /login?handoff=1&code=…`: approve by hand, as the first persona.
async fn page(State(world): State<Arc<World>>, Query(query): Query<PageQuery>) -> Response {
    let Some(code) = query.code.as_deref().and_then(parse_handoff_code) else {
        return Html("<p>No sign-in code in this address.</p>".to_owned()).into_response();
    };
    let session = world.login_answer(crate::personas::PersonaId::FIRST);
    let token = session["token"].as_str().unwrap_or_default();
    let user_id = session["user_id"].as_str().unwrap_or_default();
    let shown = format_handoff_code(&code);
    // Everything interpolated is server-made: the code (the alphabet only), a fixture token
    // and a snowflake.
    Html(format!(
        r#"<!doctype html><meta charset="utf-8"><title>Devserver sign-in</title>
<h1>Sign in to the app</h1><p>Check that the app shows this code: <b>{shown}</b></p>
<button id="ok">Sign in</button> <button id="no">Deny</button><p id="out"></p>
<script>
const post = (path, body) => fetch(path, {{method: "POST", headers: {{"Content-Type": "application/json", "Authorization": "{token}"}}, body: JSON.stringify(body)}});
document.getElementById("ok").onclick = async () => {{
  const r = await post("/api/v1/auth/handoff/complete", {{code: "{code}", user_id: "{user_id}", return_method: "code"}});
  document.getElementById("out").textContent = r.ok ? "Done: the app signs in by itself." : "Refused: " + r.status;
}};
document.getElementById("no").onclick = async () => {{
  const r = await post("/api/v1/auth/handoff/{code}/deny", {{}});
  document.getElementById("out").textContent = r.ok ? "Declined." : "Refused: " + r.status;
}};
</script>"#
    ))
    .into_response()
}
