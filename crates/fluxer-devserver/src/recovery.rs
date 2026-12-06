//! "Forgot your password?" (#1350): `POST /api/v1/auth/recover`, `GET /api/v1/auth/reset/{token}`
//! and `POST /api/v1/auth/reset`, and the scenario's `[recovery]` table.
//!
//! ```toml
//! [recovery]
//! account_identity = "username"   # "username" (default) or "email": `features.account_identity`
//! # emails_enabled = false        # `features.emails_enabled`
//! # reset_link = "valid"          # "valid" (default) or "expired": what RESET_TOKEN is
//! [settings]
//! recovery_kit = true             # the demo account has a kit: its key is RECOVERY_KEY
//! ```
//!
//! As on the fork's server (`AuthController.ts`, `AuthRecoveryKit.ts`, `AuthPassword.ts`):
//!
//! - `POST /auth/recover` answers 400 `USERNAME_SIGN_IN_ONLY` on an email instance; checks
//!   the new password (8 to 256 characters, `PASSWORD_LENGTH_INVALID`; "password" stands for
//!   a breached one, `PASSWORD_IS_TOO_COMMON`); a login that is not [`DEMO_LOGIN`] or
//!   [`MFA_LOGIN`], no kit, or another key are all `INVALID_RECOVERY_KEY` on `recovery_key`,
//!   "Invalid username or recovery key." (the server never says which). Spaces and dashes of
//!   the key are ignored and `O`, `I`, `L` read as digits. Then the kit is replaced, every
//!   session ends (the old token is refused, the first persona's gateway connections cut) and the answer is
//!   the login's (the `mfa` login's challenge for [`MFA_LOGIN`], completed by
//!   `POST /auth/login/mfa/totp` as a login is) with `recovery_key` and
//!   `recovery_kit_created_at`. As on the server, a two-factor account's recovery takes
//!   effect only once the code is accepted, and only if the kit is still the one the key
//!   opened; otherwise the ticket is deleted (`INVALID_RECOVERY_KEY`, then `SESSION_TIMEOUT`).
//!   A wrong code is `INVALID_CODE` on `code`.
//! - `GET /auth/reset/{token}` is `{"valid": …}`: [`RESET_TOKEN`] and [`RESET_TOKEN_MFA`] are
//!   valid until used, unless the scenario says `reset_link = "expired"`.
//! - `POST /auth/reset` takes a valid token once (else `INVALID_OR_EXPIRED_RESET_TOKEN` on
//!   `token`), checks the password as above, deletes the kit, ends every session and answers
//!   the login's session ([`RESET_TOKEN`]) or the `mfa` login's challenge ([`RESET_TOKEN_MFA`]).
//!
//! No captcha is asked for (the real routes need a solved one: the client's solver is tested
//! against `wiremock` in `fluxer-api`). Nothing here logs a key, a token or a password.

use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex, PoisonError};

use axum::Json;
use axum::body::Bytes;
use axum::extract::{Path, State};
use axum::response::{IntoResponse, Response};
use serde::Deserialize;
use serde_json::{Value, json};

use crate::chat::Refused;
use crate::personas::PersonaId;
use crate::scenario::World;
use crate::settings::timestamp;
use crate::{DEMO_LOGIN, MFA_LOGIN};

/// The demo account's reset link token: valid once (unless the scenario says expired).
pub const RESET_TOKEN: &str = "DevserverResetToken000000000000000000000000000000000000000000001";
/// The reset token of an account with two-factor authentication.
pub const RESET_TOKEN_MFA: &str =
    "DevserverResetToken000000000000000000000000000000000000000000002";
/// The demo account's recovery key when the scenario gives it a kit (`[settings]
/// recovery_kit = true`): the account's first key.
pub const RECOVERY_KEY: &str = "DEVK-EY00-0000-0000-0000-0000-0000-0001";
/// The password this server treats as breached (`PASSWORD_IS_TOO_COMMON`).
pub const COMMON_PASSWORD: &str = "password";

/// `[recovery]` of a scenario.
#[derive(Clone, Debug, Deserialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct RecoveryConfig {
    #[serde(default = "default_identity")]
    pub(crate) account_identity: String,
    #[serde(default)]
    pub(crate) emails_enabled: bool,
    #[serde(default)]
    pub(crate) reset_link: ResetLink,
}

fn default_identity() -> String {
    "username".to_owned()
}

/// What [`RESET_TOKEN`] is.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Deserialize)]
#[serde(rename_all = "lowercase")]
pub(crate) enum ResetLink {
    #[default]
    Valid,
    Expired,
}

/// The recovery routes' state, fixed when the server starts but for the used tokens.
#[derive(Default)]
pub(crate) struct RecoveryServer {
    username_sign_in: bool,
    expired: bool,
    used: AtomicBool,
    used_mfa: AtomicBool,
    /// The kit key a two-factor recovery opened, until its code is accepted
    /// (`PendingRecovery`). `Debug` shows only whether there is one.
    pending: Mutex<Option<String>>,
    /// The `mfa` login's ticket was deleted (a recovery's kit changed meanwhile): every code
    /// for it is answered `SESSION_TIMEOUT`.
    ticket_dead: AtomicBool,
    /// `POST /auth/forgot`'s requests (#1461, `forgot.rs`).
    pub(crate) forgot: crate::forgot::ForgotRequests,
}

impl std::fmt::Debug for RecoveryServer {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        // Switches only: the held key is a secret.
        f.debug_struct("RecoveryServer")
            .field("username_sign_in", &self.username_sign_in)
            .field("expired", &self.expired)
            .field(
                "pending",
                &self
                    .pending
                    .lock()
                    .unwrap_or_else(PoisonError::into_inner)
                    .is_some(),
            )
            .finish_non_exhaustive()
    }
}

/// What `POST /auth/login/mfa/totp` does with the `mfa` login's ticket.
pub(crate) enum CodeStep {
    /// The code is accepted: sign in.
    SignIn,
    /// Refused with this error.
    Refused(Refused),
}

impl RecoveryServer {
    /// The state of `config` (an email instance with expired links without one, as the
    /// discovery fixture is an email instance); `config` is written into `well_known`.
    pub(crate) fn load(config: Option<&RecoveryConfig>, well_known: &mut Value) -> Self {
        let Some(config) = config else {
            return Self {
                expired: true,
                ..Self::default()
            };
        };
        well_known["features"]["account_identity"] = json!(config.account_identity);
        well_known["features"]["emails_enabled"] = json!(config.emails_enabled);
        Self {
            username_sign_in: config.account_identity == "username",
            expired: config.reset_link == ResetLink::Expired,
            ..Self::default()
        }
    }

    /// People sign in with a username here (else with an email address).
    pub(crate) fn username_sign_in(&self) -> bool {
        self.username_sign_in
    }

    /// The flag of `token` when it is one of this server's.
    fn used_flag(&self, token: &str) -> Option<&AtomicBool> {
        match token {
            RESET_TOKEN => Some(&self.used),
            RESET_TOKEN_MFA => Some(&self.used_mfa),
            _ => None,
        }
    }

    /// Holds a two-factor recovery that opened the kit with `key`.
    fn hold(&self, key: String) {
        *self.pending.lock().unwrap_or_else(PoisonError::into_inner) = Some(key);
        self.ticket_dead.store(false, Ordering::SeqCst);
    }

    fn valid(&self, token: &str) -> bool {
        !self.expired
            && self
                .used_flag(token)
                .is_some_and(|used| !used.load(Ordering::SeqCst))
    }
}

/// `normalizeRecoveryKey` (`RecoveryKeyUtils.ts`): the 32 characters, or `None`.
fn normalize_key(input: &str) -> Option<String> {
    let mut key = String::new();
    for character in input.chars() {
        if character.is_whitespace() || character == '-' {
            continue;
        }
        let upper = character.to_ascii_uppercase();
        let mapped = match upper {
            'O' => '0',
            'I' | 'L' => '1',
            other => other,
        };
        if !"0123456789ABCDEFGHJKMNPQRSTVWXYZ".contains(mapped) {
            return None;
        }
        key.push(mapped);
    }
    (key.len() == 32).then_some(key)
}

/// The new password's checks (`PasswordType`, `isPasswordPwned`).
fn check_password(body: &Value) -> Result<(), Refused> {
    let password = body["password"].as_str().unwrap_or_default();
    if !(8..=256).contains(&password.chars().count()) {
        return Err(Refused::form_message(
            "password",
            "PASSWORD_LENGTH_INVALID",
            "String length must be between 8 and 256 characters.",
        ));
    }
    if password == COMMON_PASSWORD {
        return Err(Refused::form_message(
            "password",
            "PASSWORD_IS_TOO_COMMON",
            "Your password is too common. Please choose a less predictable password.",
        ));
    }
    Ok(())
}

impl World {
    /// `POST /auth/recover`.
    pub(crate) fn recover_account(&self, body: &Value) -> Result<Value, Refused> {
        if !self.recovery.username_sign_in {
            return Err(Refused::new(
                400,
                "USERNAME_SIGN_IN_ONLY",
                "This is only available on instances where people sign in with a username.",
            ));
        }
        check_password(body)?;
        let invalid = || {
            Refused::form_message(
                "recovery_key",
                "INVALID_RECOVERY_KEY",
                "Invalid username or recovery key.",
            )
        };
        let login = body["login"].as_str().unwrap_or_default();
        if login != DEMO_LOGIN && login != MFA_LOGIN {
            return Err(invalid());
        }
        let key =
            normalize_key(body["recovery_key"].as_str().unwrap_or_default()).ok_or_else(invalid)?;
        let mut mutable = self.lock();
        if !mutable.account.kit_matches(&key) {
            return Err(invalid());
        }
        let at = mutable.settings.clock_ms;
        if login == MFA_LOGIN {
            // As the server: a two-factor account's new password and key take effect only once
            // its code is accepted (`applyPendingRecovery`), and only if the kit is still the
            // one this key opened.
            let new_key = mutable.account.peek_next_key();
            drop(mutable);
            self.recovery.hold(key);
            let mut answer = self.login_mfa.clone();
            answer["recovery_key"] = json!(new_key);
            answer["recovery_kit_created_at"] = timestamp(at);
            return Ok(answer);
        }
        let new_key = mutable.account.replace_kit(at);
        mutable.account.end_sessions();
        drop(mutable);
        // Its connections end; the other personas' sessions go on.
        self.connections.drop_persona(self, PersonaId::FIRST);
        let mut answer = self.login_answer(PersonaId::FIRST);
        answer["recovery_key"] = json!(new_key);
        answer["recovery_kit_created_at"] = timestamp(at);
        Ok(answer)
    }

    /// The code step of the `mfa` login's ticket (`AuthLogin.ts` `loginMfaTotp`): a dead
    /// ticket is `SESSION_TIMEOUT` on `ticket`, a wrong code `INVALID_CODE` on `code`; a right
    /// one applies a held recovery when the kit is still the one it opened (it ends every
    /// session and replaces the kit), and otherwise deletes the ticket and answers
    /// `INVALID_RECOVERY_KEY` on `recovery_key` (`applyPendingRecovery`).
    pub(crate) fn mfa_code_step(&self, code_ok: bool) -> CodeStep {
        if self.recovery.ticket_dead.load(Ordering::SeqCst) {
            return CodeStep::Refused(Refused::form_message(
                "ticket",
                "SESSION_TIMEOUT",
                "Session timed out. Refresh the page and log in again.",
            ));
        }
        if !code_ok {
            return CodeStep::Refused(Refused::form_message(
                "code",
                "INVALID_CODE",
                "Invalid code.",
            ));
        }
        let held = self
            .recovery
            .pending
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .take();
        let Some(key) = held else {
            return CodeStep::SignIn;
        };
        let mut mutable = self.lock();
        if !mutable.account.kit_matches(&key) {
            drop(mutable);
            self.recovery.ticket_dead.store(true, Ordering::SeqCst);
            return CodeStep::Refused(Refused::form_message(
                "recovery_key",
                "INVALID_RECOVERY_KEY",
                "Invalid username or recovery key.",
            ));
        }
        let at = mutable.settings.clock_ms;
        mutable.account.replace_kit(at);
        mutable.account.end_sessions();
        drop(mutable);
        self.connections.drop_persona(self, PersonaId::FIRST);
        CodeStep::SignIn
    }

    /// `POST /auth/reset`.
    pub(crate) fn reset_password(&self, body: &Value) -> Result<Value, Refused> {
        let token = body["token"].as_str().unwrap_or_default();
        let invalid = || {
            Refused::form_message(
                "token",
                "INVALID_OR_EXPIRED_RESET_TOKEN",
                "Invalid or expired password reset token.",
            )
        };
        if !self.recovery.valid(token) {
            return Err(invalid());
        }
        check_password(body)?;
        let Some(used) = self.recovery.used_flag(token) else {
            return Err(invalid());
        };
        if used.swap(true, Ordering::SeqCst) {
            return Err(invalid());
        }
        let mut mutable = self.lock();
        mutable.account.delete_kit();
        mutable.account.end_sessions();
        drop(mutable);
        // Its connections end; the other personas' sessions go on.
        self.connections.drop_persona(self, PersonaId::FIRST);
        Ok(if token == RESET_TOKEN_MFA {
            self.login_mfa.clone()
        } else {
            self.login_answer(PersonaId::FIRST)
        })
    }
}

fn answer(result: Result<Value, Refused>) -> Response {
    match result {
        Ok(body) => Json(body).into_response(),
        Err(refused) => crate::http::refused(refused),
    }
}

fn json_body(bytes: &Bytes) -> Value {
    serde_json::from_slice(bytes).unwrap_or(Value::Null)
}

/// `POST /api/v1/auth/recover`.
pub(crate) async fn recover(State(world): State<Arc<World>>, bytes: Bytes) -> Response {
    answer(world.recover_account(&json_body(&bytes)))
}

/// `GET /api/v1/auth/reset/{token}`.
pub(crate) async fn validate(
    State(world): State<Arc<World>>,
    Path(token): Path<String>,
) -> Response {
    Json(json!({"valid": world.recovery.valid(&token)})).into_response()
}

/// `POST /api/v1/auth/reset`.
pub(crate) async fn reset(State(world): State<Arc<World>>, bytes: Bytes) -> Response {
    answer(world.reset_password(&json_body(&bytes)))
}
