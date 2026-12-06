//! "Forgot your password?" on an email instance (#1461): `POST /api/v1/auth/forgot`.
//!
//! As the fork's server (`AuthController.ts`, `AuthPassword.ts` `forgotPassword`): on an
//! instance where people sign in with a username it is refused (400
//! `USERNAME_SIGN_IN_ONLY`, `RequireEmailAccountIdentity`); an address that is not one is
//! `INVALID_FORM_BODY` on `email`; an address at `nomail.invalid` stands for a domain that
//! cannot receive mail (`EMAIL_DOMAIN_CANNOT_RECEIVE_MAIL`); past five requests for one
//! address in thirty minutes it answers 429. Anything else is a 204, whether an account uses
//! the address or not, and no email goes anywhere. No captcha is asked for, as the other
//! recovery routes (see `recovery.rs`). Nothing here logs an address.

use std::collections::HashMap;
use std::sync::{Arc, Mutex, PoisonError};
use std::time::{Duration, Instant};

use axum::body::Bytes;
use axum::extract::State;
use axum::http::StatusCode;
use axum::http::header::RETRY_AFTER;
use axum::response::{IntoResponse, Response};
use serde_json::{Value, json};

use crate::chat::Refused;
use crate::scenario::World;

/// `password_reset:email:*`: five requests for one address in thirty minutes.
const PER_ADDRESS: usize = 5;
const WINDOW: Duration = Duration::from_secs(30 * 60);
/// The domain this server treats as one that cannot receive mail.
pub const NO_MAIL_DOMAIN: &str = "nomail.invalid";

/// The requests made, by address (lower case), for the rate limit.
#[derive(Default)]
pub(crate) struct ForgotRequests {
    made: Mutex<HashMap<String, Vec<Instant>>>,
}

impl std::fmt::Debug for ForgotRequests {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        // Counts only: the addresses are personal.
        let made = self.made.lock().unwrap_or_else(PoisonError::into_inner);
        f.debug_struct("ForgotRequests")
            .field("addresses", &made.len())
            .finish()
    }
}

impl ForgotRequests {
    /// Counts a request for `address`: the wait when it is over the limit.
    fn count(&self, address: &str) -> Option<Duration> {
        let now = Instant::now();
        let mut made = self.made.lock().unwrap_or_else(PoisonError::into_inner);
        let times = made.entry(address.to_lowercase()).or_default();
        times.retain(|at| now.duration_since(*at) < WINDOW);
        if times.len() >= PER_ADDRESS {
            let oldest = times.first().copied().unwrap_or(now);
            return Some(WINDOW.saturating_sub(now.duration_since(oldest)));
        }
        times.push(now);
        None
    }
}

/// What the request comes to.
enum Outcome {
    Sent,
    Refused(Refused),
    RateLimited(Duration),
}

fn forgot_password(world: &World, body: &Value) -> Outcome {
    if world.recovery.username_sign_in() {
        return Outcome::Refused(Refused::new(
            400,
            "USERNAME_SIGN_IN_ONLY",
            "This is only available on instances where people sign in with an email address.",
        ));
    }
    let email = body["email"].as_str().unwrap_or_default().trim();
    let Some((local, domain)) = email.split_once('@') else {
        return Outcome::Refused(invalid_email());
    };
    if local.is_empty() || !domain.contains('.') || email.len() > 254 {
        return Outcome::Refused(invalid_email());
    }
    if let Some(wait) = world.recovery.forgot.count(email) {
        return Outcome::RateLimited(wait);
    }
    if domain.eq_ignore_ascii_case(NO_MAIL_DOMAIN) {
        return Outcome::Refused(Refused::form_message(
            "email",
            "EMAIL_DOMAIN_CANNOT_RECEIVE_MAIL",
            "That email domain cannot receive mail. Use an address on a domain that accepts \
             email.",
        ));
    }
    Outcome::Sent
}

fn invalid_email() -> Refused {
    Refused::form_message("email", "INVALID_EMAIL_ADDRESS", "Invalid email address.")
}

/// `POST /api/v1/auth/forgot`.
pub(crate) async fn forgot(State(world): State<Arc<World>>, bytes: Bytes) -> Response {
    let body: Value = serde_json::from_slice(&bytes).unwrap_or(Value::Null);
    match forgot_password(&world, &body) {
        Outcome::Sent => StatusCode::NO_CONTENT.into_response(),
        Outcome::Refused(refused) => crate::http::refused(refused),
        Outcome::RateLimited(wait) => {
            let seconds = wait.as_secs().max(1);
            (
                StatusCode::TOO_MANY_REQUESTS,
                [(RETRY_AFTER, seconds.to_string())],
                axum::Json(json!({
                    "code": "RATE_LIMITED",
                    "message": "You are being rate limited.",
                    "retry_after": seconds,
                    "global": false,
                })),
            )
                .into_response()
        }
    }
}
