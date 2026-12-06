//! The account and security routes (Settings plan, Task 6; spec §8), answered as the fork's
//! API does:
//!
//! - the identity check is `sudo.rs`'s, and once the authenticator app is on, a code of the
//!   account's own secret (at the scenario's time) or an unused backup code answers it too
//!   (`AuthMfa.ts` `verifySudoMfa`, `verifyMfaCode` with `allowBackup`);
//! - `POST /users/@me/password` (`UserAccountController.ts:565-604`): `new_password` 8–256
//!   characters (`PASSWORD_LENGTH_INVALID`), then the check, which hands out no token; the
//!   password changes, the recovery kit is deleted, every session ends and a new one replaces
//!   the current one: `{token, auth_session_id_hash}`. The old token is refused from then on,
//!   over REST (401) and on the gateway (4004), whose connections are cut;
//! - `GET`, `POST /users/@me/recovery-kit` (`UserAuthController.ts:150-197`): the status; a new
//!   key (32 characters in groups of four) after the check;
//! - `GET /auth/sessions`, `POST /auth/sessions/logout` (`AuthController.ts:425-469`): the
//!   scenario's devices; up to 100 `session_id_hashes` after the check;
//! - `POST /users/@me/mfa/totp/enable` (`UserAuthController.ts:66-96`, `UserAuth.ts`): the code
//!   is checked against `secret` first (400 `INVALID_CODE` on `code`; SHA-1, six digits, 30 s,
//!   one step either side, `TotpGenerator.ts`), then the check, then `TWO_FA_ALREADY_ENABLED`
//!   when it is on; ten backup codes `xxxx-xxxx`, `USER_UPDATE` with `mfa_enabled` and
//!   authenticator type 0;
//! - `POST /users/@me/mfa/totp/disable` (`:97-123`): `code` is also the check's answer (an
//!   authenticator or backup code); `TWO_FACTOR_REQUIRED` when it is off; `USER_UPDATE`;
//! - `POST /users/@me/mfa/backup-codes` (`:124-145`): the list, or a new one with
//!   `regenerate`, after the check;
//! - passkeys (`GET`, `PATCH`, `DELETE /users/@me/mfa/webauthn/credentials[/{id}]`): the
//!   scenario's list; rename (1–100) and delete after the check, `UNKNOWN_WEBAUTHN_CREDENTIAL`;
//! - `GET /oauth2/@me/authorizations`, `POST .../revoke` (`OAuth2Controller.ts:350-416`): no
//!   check; 1–100 `application_ids`;
//! - `POST /users/@me/disable` (`UserAccountController.ts:927-954`): the check (no token),
//!   every session ends, 204;
//! - `POST /users/@me/delete` (`:955-980`, `UserAccountLifecycleService.selfDelete`): the
//!   check, then `USER_OWNS_GUILDS` while the user owns a community; on the fork an empty 204,
//!   and every session ends.
//!
//! Signing in again after the sessions ended answers a new token (and re-enables a disabled
//! account, as the server does). No secret, code, key, password or token is logged; `Debug` of
//! the state shows counts only. Every value is made up and deterministic: the clock is the
//! scenario's (`settings.rs`), the keys and codes are counters.
//!
//! Differences, deliberate: the login route still takes the demo password after a change; a
//! code is not locked against reuse for 90 seconds; passkeys cannot be registered.

use std::collections::BTreeMap;
use std::fmt;

use fluxer_proto::Snowflake;
use ring::hmac;
use serde_json::{Map, Value, json};

use crate::chat::{Refused, snowflake};
use crate::personas::{PersonaId, SessionToken};
use crate::request_log::AuthSeen;
use crate::scenario::{Mutable, World};
use crate::settings::timestamp;

/// `UserAuthenticatorTypes.TOTP`.
const TOTP_TYPE: u64 = 0;
/// `TotpGenerator` defaults: 30 s steps, six digits, one step either side.
const TOTP_STEP_SECONDS: u64 = 30;
const TOTP_DIGITS: u32 = 6;
const TOTP_WINDOW: u64 = 1;
/// Ten backup codes (`AuthUtility.generateBackupCodes`).
const BACKUP_CODES: usize = 10;
/// `session_id_hashes` and `application_ids` hold at most 100.
const MAX_IDS: usize = 100;

/// What the account routes keep while the server runs.
#[derive(Default)]
pub(crate) struct AccountState {
    /// The tokens the server accepts and the persona each signs in (multi-instance plan,
    /// Task 2): the first persona's one is gone once every session ended.
    sessions: BTreeMap<String, PersonaId>,
    /// The personas a login has answered since the server started (#1547): the first login
    /// of each gets the session it already has (the fixture token, which a client restarted
    /// against another server still holds), every later password login a new one.
    logged_in: std::collections::BTreeSet<PersonaId>,
    /// The recovery kit's key and creation time.
    recovery_kit: Option<(String, u64)>,
    kits_made: u64,
    /// `GET /auth/sessions` (the first persona's devices), the current one included.
    devices: Vec<Value>,
    passkeys: Vec<Value>,
    authorizations: Vec<Value>,
    /// The authenticator app's Base32 secret, once enabled.
    totp_secret: Option<String>,
    /// The backup codes and whether each was used.
    backup_codes: Vec<(String, bool)>,
    code_sets: u64,
    /// Members of the private user set by these routes.
    user: Map<String, Value>,
}

impl fmt::Debug for AccountState {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        // Counts and switches only: the rest is secret.
        f.debug_struct("AccountState")
            .field("sessions", &self.sessions.len())
            .field("recovery_kit", &self.recovery_kit.is_some())
            .field("devices", &self.devices.len())
            .field("passkeys", &self.passkeys.len())
            .field("authorizations", &self.authorizations.len())
            .field("totp", &self.totp_secret.is_some())
            .field("backup_codes", &self.backup_codes.len())
            .finish_non_exhaustive()
    }
}

impl AccountState {
    pub(crate) fn new(
        sessions: BTreeMap<String, PersonaId>,
        devices: Vec<Value>,
        passkeys: Vec<Value>,
        authorizations: Vec<Value>,
        recovery_kit_at: Option<u64>,
    ) -> Self {
        let mut state = Self {
            sessions,
            devices,
            passkeys,
            authorizations,
            ..Self::default()
        };
        if let Some(at) = recovery_kit_at {
            let key = state.next_recovery_key();
            state.recovery_kit = Some((key, at));
        }
        state
    }

    /// Sets a member of the private user.
    pub(crate) fn set_user(&mut self, key: &str, value: Value) {
        self.user.insert(key.to_owned(), value);
    }

    /// The account has an authenticator from the start (the scenario's `[serveradmin]
    /// account_has_2fa`): its private user says so (`mfa_enabled`, `TOTP` in
    /// `authenticator_types`), as after enabling one, so a client offers the code.
    pub(crate) fn start_with_authenticator(&mut self) {
        self.set_user("mfa_enabled", json!(true));
        self.set_user("authenticator_types", json!([TOTP_TYPE]));
    }

    /// The private user with the members these routes set.
    pub(crate) fn overlay_user(&self, user: &mut Value) {
        if let Some(fields) = user.as_object_mut() {
            for (key, value) in &self.user {
                fields.insert(key.clone(), value.clone());
            }
        }
    }

    /// The persona `token` signs in, while its session lasts.
    pub(crate) fn session(&self, token: &str) -> Option<PersonaId> {
        self.sessions.get(token).copied()
    }

    /// A live token of `persona`.
    fn token_of(&self, persona: PersonaId) -> Option<String> {
        self.sessions
            .iter()
            .find(|(_, of)| **of == persona)
            .map(|(token, _)| token.clone())
    }

    /// `token`'s session ends (`POST /auth/logout`); whether it was one.
    fn end(&mut self, token: &str) -> bool {
        self.sessions.remove(token).is_some()
    }

    /// The tokens of the first persona: the account these routes manage.
    fn end_first(&mut self) {
        self.sessions
            .retain(|_, persona| *persona != PersonaId::FIRST);
    }

    /// Whether `key` (normalized: 32 characters, no dashes) is the kit's (#1350).
    pub(crate) fn kit_matches(&self, key: &str) -> bool {
        self.recovery_kit
            .as_ref()
            .is_some_and(|(kit, _)| kit.replace('-', "") == key)
    }

    /// A new kit made at `at` in place of the old one: its key (#1350).
    pub(crate) fn replace_kit(&mut self, at: u64) -> String {
        let key = self.next_recovery_key();
        self.recovery_kit = Some((key.clone(), at));
        key
    }

    /// Deletes the kit (a reset link's new password, #1350).
    pub(crate) fn delete_kit(&mut self) {
        self.recovery_kit = None;
    }

    /// Ends every session of the first persona; its next login gets a new token (#1350).
    pub(crate) fn end_sessions(&mut self) {
        self.revoke_all();
    }

    /// The key [`AccountState::replace_kit`] would make next, without making it (#1350: a
    /// two-factor recovery's key is announced at once and made once the code is accepted).
    pub(crate) fn peek_next_key(&self) -> String {
        let mut copy = Self {
            kits_made: self.kits_made,
            ..Self::default()
        };
        copy.next_recovery_key()
    }

    fn next_recovery_key(&mut self) -> String {
        self.kits_made += 1;
        // `formatRecoveryKey`: 32 characters in groups of four. Visibly made up.
        let key = format!("DEVKEY{:026}", self.kits_made);
        key.as_bytes()
            .chunks(4)
            .map(|group| String::from_utf8_lossy(group).into_owned())
            .collect::<Vec<_>>()
            .join("-")
    }

    fn new_backup_codes(&mut self) {
        self.code_sets += 1;
        let set = self.code_sets;
        self.backup_codes = (1..=BACKUP_CODES)
            .map(|n| (format!("{set:04x}-{n:04x}"), false))
            .collect();
    }

    fn backup_codes_json(&self) -> Value {
        json!({
            "backup_codes": self
                .backup_codes
                .iter()
                .map(|(code, consumed)| json!({"code": code, "consumed": consumed}))
                .collect::<Vec<_>>(),
        })
    }

    /// Whether `code` is the authenticator's at `now_ms` or, with `backup`, an unused backup
    /// code, which is then used up.
    fn accepts_code(&mut self, code: &str, now_ms: u64, backup: bool) -> bool {
        let Some(secret) = &self.totp_secret else {
            return false;
        };
        if totp_accepts(secret, code, now_ms) {
            return true;
        }
        if backup {
            let wanted = normalise_backup_code(code);
            if let Some(entry) = self
                .backup_codes
                .iter_mut()
                .find(|(known, consumed)| !consumed && normalise_backup_code(known) == wanted)
            {
                entry.1 = true;
                return true;
            }
        }
        false
    }

    /// Every session of the first persona ends.
    fn revoke_all(&mut self) {
        self.end_first();
        self.devices.clear();
    }

    /// A new session of the first persona replaces every one there was: its token and hash.
    /// `serial` numbers it ([`TokenRegistry::next_serial`](crate::personas::TokenRegistry)).
    fn replace_sessions(&mut self, now: Value, serial: u64) -> (String, String) {
        let token = issued_token(serial);
        let hash = format!("DEVSERVER-SESSION-HASH-{serial}");
        let client_info = self
            .devices
            .iter()
            .find(|session| session["current"] == json!(true))
            .map_or(Value::Null, |session| session["client_info"].clone());
        self.devices = vec![json!({
            "id_hash": hash,
            "client_info": client_info,
            "masked_ip": "198.51.100.7",
            "approx_last_used_at": now,
            "current": true,
        })];
        self.end_first();
        self.sessions.insert(token.clone(), PersonaId::FIRST);
        (token, hash)
    }
}

/// A token handed out while the server runs. Visibly made up.
fn issued_token(serial: u64) -> String {
    format!("devserver-token.{serial}")
}

/// The six-digit code of `secret` (Base32, as the server takes it) at `unix_ms`
/// (`TotpGenerator`: HMAC-SHA-1, 30-second steps from the Unix epoch); `None` when `secret`
/// is not Base32.
#[must_use]
pub fn totp_code(secret: &str, unix_ms: u64) -> Option<String> {
    let key = base32(secret)?;
    Some(hotp(&key, unix_ms / 1000 / TOTP_STEP_SECONDS, TOTP_DIGITS))
}

fn totp_accepts(secret: &str, code: &str, now_ms: u64) -> bool {
    if code.len() != TOTP_DIGITS as usize || !code.bytes().all(|b| b.is_ascii_digit()) {
        return false;
    }
    let Some(key) = base32(secret) else {
        return false;
    };
    let counter = now_ms / 1000 / TOTP_STEP_SECONDS;
    (counter.saturating_sub(TOTP_WINDOW)..=counter.saturating_add(TOTP_WINDOW))
        .any(|step| hotp(&key, step, TOTP_DIGITS) == code)
}

/// RFC 4226 with HMAC-SHA-1.
fn hotp(key: &[u8], counter: u64, digits: u32) -> String {
    let key = hmac::Key::new(hmac::HMAC_SHA1_FOR_LEGACY_USE_ONLY, key);
    let tag = hmac::sign(&key, &counter.to_be_bytes());
    let mac = tag.as_ref();
    let offset = usize::from(mac[mac.len() - 1] & 0x0f);
    let binary = (u32::from(mac[offset] & 0x7f) << 24)
        | (u32::from(mac[offset + 1]) << 16)
        | (u32::from(mac[offset + 2]) << 8)
        | u32::from(mac[offset + 3]);
    let code = binary % 10_u32.pow(digits);
    format!("{code:0width$}", width = digits as usize)
}

/// `TotpGenerator.normalizeBase32` and `base32ToBytes`: spaces, dashes and padding ignored,
/// any case.
fn base32(input: &str) -> Option<Vec<u8>> {
    const ALPHABET: &[u8; 32] = b"ABCDEFGHIJKLMNOPQRSTUVWXYZ234567";
    let cleaned: Vec<u8> = input
        .trim()
        .bytes()
        .filter(|b| !b.is_ascii_whitespace() && *b != b'-')
        .map(|b| b.to_ascii_uppercase())
        .collect();
    let cleaned = cleaned
        .iter()
        .rposition(|b| *b != b'=')
        .map_or(&[][..], |end| &cleaned[..=end]);
    if cleaned.is_empty() {
        return None;
    }
    let mut out = Vec::with_capacity(cleaned.len() * 5 / 8);
    let (mut buffer, mut bits) = (0_u32, 0_u32);
    for byte in cleaned {
        let value = ALPHABET.iter().position(|known| known == byte)?;
        buffer = (buffer << 5) | u32::try_from(value).ok()?;
        bits += 5;
        if bits >= 8 {
            bits -= 8;
            out.push(u8::try_from((buffer >> bits) & 0xff).ok()?);
        }
    }
    Some(out)
}

/// `normalizeBackupCode`: lowercase, without spaces and dashes.
fn normalise_backup_code(code: &str) -> String {
    code.chars()
        .filter(|c| !c.is_whitespace() && *c != '-')
        .flat_map(char::to_lowercase)
        .collect()
}

fn unknown_passkey() -> Refused {
    Refused::new(
        404,
        "UNKNOWN_WEBAUTHN_CREDENTIAL",
        "Unknown WebAuthn credential.",
    )
}

/// A list of ids of at most [`MAX_IDS`] (at least one when `min_one`), or a form error.
fn id_list(body: &Value, key: &'static str, min_one: bool) -> Result<Vec<String>, Refused> {
    let ids: Option<Vec<String>> = body[key].as_array().map(|items| {
        items
            .iter()
            .filter_map(|item| item.as_str().map(str::to_owned))
            .collect()
    });
    match ids {
        Some(ids)
            if ids.len() <= MAX_IDS
                && (!min_one || !ids.is_empty())
                && body[key]
                    .as_array()
                    .is_some_and(|all| all.len() == ids.len()) =>
        {
            Ok(ids)
        }
        _ => Err(Refused::form(key, "INVALID_FORMAT")),
    }
}

impl World {
    /// The persona a live session's `token` signs in.
    pub(crate) fn session_of(&self, token: Option<&str>) -> Option<PersonaId> {
        token.and_then(|token| self.lock().account.session(token))
    }

    /// What the request log says of `token`.
    pub(crate) fn auth_seen(&self, token: Option<&str>) -> AuthSeen {
        let Some(token) = token else {
            return AuthSeen::None;
        };
        if let Some(persona) = self.session_of(Some(token)) {
            return AuthSeen::Own(self.persona(persona).user_id);
        }
        match self.tokens.owner(token) {
            Some(owner) if owner != self.world_id => AuthSeen::Foreign,
            _ => AuthSeen::Unknown,
        }
    }

    /// The answer of a password login of `persona`: its session's token, a new one when it
    /// has none (after a logout, or when every session of the first persona had ended, which
    /// also re-enables a disabled account).
    pub(crate) fn login_answer(&self, persona: PersonaId) -> Value {
        self.session_answer(persona, false)
    }

    /// The answer of a password login (`POST /auth/login`, its two-factor step): after the
    /// persona's first login, a session of its own with a new token, as the server makes one
    /// per login. Sharing the token of an earlier session let that session's late
    /// `POST /auth/logout` end this one (#1547). The first login still gets the session the
    /// persona has (the fixture token), which tests restarting a client against a new server
    /// rely on. When every session of the first persona had ended, as
    /// [`World::login_answer`].
    pub(crate) fn password_login_answer(&self, persona: PersonaId) -> Value {
        self.session_answer(persona, true)
    }

    fn session_answer(&self, persona: PersonaId, fresh: bool) -> Value {
        let mut mutable = self.lock();
        let live = mutable.account.token_of(persona);
        let first = mutable.account.logged_in.insert(persona);
        let token = match live {
            Some(token) if !fresh || first => token,
            None if persona == PersonaId::FIRST && mutable.account.devices.is_empty() => {
                let now = mutable.settings.now();
                let serial = self.tokens.next_serial();
                mutable.account.replace_sessions(now, serial).0
            }
            _ => {
                let token = issued_token(self.tokens.next_serial());
                mutable.account.sessions.insert(token.clone(), persona);
                token
            }
        };
        drop(mutable);
        self.tokens.register(self.world_id, &token);
        let mut answer = match &self.persona(persona).own {
            Some(own) => own.login_ok.clone(),
            None => self.login_ok.clone(),
        };
        answer["token"] = json!(token);
        answer
    }

    /// `POST /auth/logout`: `token`'s session ends, and its gateway connections with it. The
    /// other sessions, of this persona or another, go on.
    pub(crate) fn logout(&self, token: &str) {
        if self.lock().account.end(token) {
            self.connections.drop_token(self, &SessionToken::new(token));
        }
    }

    /// The identity check, with the account's own authenticator: the token of the answer.
    pub(crate) fn identity(
        mutable: &mut Mutable,
        token: Option<&str>,
        body: &Value,
    ) -> Result<String, Refused> {
        if body["mfa_method"].as_str() == Some("totp")
            && let Some(code) = body["mfa_code"].as_str()
        {
            let now = mutable.settings.clock_ms;
            if mutable.account.accepts_code(code, now, true) {
                return Ok(mutable.admin.sudo.issue_token());
            }
        }
        mutable.admin.sudo.verify(token, body)
    }

    /// Ends every session of the first persona, the account these routes manage: its tokens
    /// are refused and its gateway connections are cut. Other personas' sessions go on.
    fn end_sessions(&self) {
        self.lock().account.revoke_all();
        self.connections.drop_persona(self, PersonaId::FIRST);
    }

    /// The private user, after a change of these routes, as `USER_UPDATE`.
    fn user_changed(&self, mutable: &Mutable) -> Value {
        let user = self.user_now(mutable);
        self.dispatch("USER_UPDATE", user.clone());
        user
    }

    /// `POST /users/@me/password`: `{token, auth_session_id_hash}`.
    pub(crate) fn change_password(
        &self,
        body: &Value,
        token: Option<&str>,
    ) -> Result<Value, Refused> {
        let new_password = body["new_password"]
            .as_str()
            .map(str::trim)
            .filter(|password| (8..=256).contains(&password.chars().count()))
            .ok_or_else(|| {
                Refused::form_message(
                    "new_password",
                    "PASSWORD_LENGTH_INVALID",
                    "String length must be between 8 and 256 characters.",
                )
            })?
            .to_owned();
        let mut mutable = self.lock();
        // `issueSudoToken: false`.
        Self::identity(&mut mutable, token, body)?;
        mutable.admin.sudo.set_password(new_password);
        mutable.account.recovery_kit = None;
        let now = mutable.settings.now();
        let serial = self.tokens.next_serial();
        let (token, hash) = mutable.account.replace_sessions(now.clone(), serial);
        mutable.account.set_user("password_last_changed_at", now);
        drop(mutable);
        self.tokens.register(self.world_id, &token);
        // The old session's connections end; the client identifies again with the new token.
        // Other personas' sessions go on.
        self.connections.drop_persona(self, PersonaId::FIRST);
        Ok(json!({"token": token, "auth_session_id_hash": hash}))
    }

    /// `GET /users/@me/recovery-kit`.
    pub(crate) fn recovery_kit_status(&self) -> Value {
        let mutable = self.lock();
        match &mutable.account.recovery_kit {
            Some((_, at)) => json!({"has_recovery_kit": true, "created_at": timestamp(*at)}),
            None => json!({"has_recovery_kit": false, "created_at": null}),
        }
    }

    /// `POST /users/@me/recovery-kit`: the key, and the check's token.
    pub(crate) fn create_recovery_kit(
        &self,
        body: &Value,
        token: Option<&str>,
    ) -> Result<(Value, String), Refused> {
        let mut mutable = self.lock();
        let token = Self::identity(&mut mutable, token, body)?;
        let key = mutable.account.next_recovery_key();
        let at = mutable.settings.clock_ms;
        mutable.account.recovery_kit = Some((key.clone(), at));
        Ok((
            json!({"recovery_key": key, "created_at": timestamp(at)}),
            token,
        ))
    }

    /// `GET /auth/sessions`.
    pub(crate) fn auth_sessions(&self) -> Value {
        Value::Array(self.lock().account.devices.clone())
    }

    /// `POST /auth/sessions/logout`: the check's token.
    pub(crate) fn logout_sessions(
        &self,
        body: &Value,
        token: Option<&str>,
    ) -> Result<String, Refused> {
        let hashes = id_list(body, "session_id_hashes", false)?;
        let mut mutable = self.lock();
        let token = Self::identity(&mut mutable, token, body)?;
        let ends_current = mutable.account.devices.iter().any(|session| {
            session["current"] == json!(true)
                && hashes.iter().any(|hash| session["id_hash"] == json!(hash))
        });
        mutable
            .account
            .devices
            .retain(|session| !hashes.iter().any(|hash| session["id_hash"] == json!(hash)));
        drop(mutable);
        if ends_current {
            self.end_sessions();
        }
        Ok(token)
    }

    /// Whether the authenticator app is on: the account's own secret, or the scenario's
    /// `[serveradmin] account_has_2fa`.
    fn totp_on(mutable: &Mutable) -> bool {
        mutable.account.totp_secret.is_some() || mutable.admin.sudo.has_2fa()
    }

    /// The authenticator types and `mfa_enabled` of the private user, `TOTP` on or off.
    fn set_totp_type(&self, mutable: &mut Mutable, on: bool) {
        let user = self.user_now(mutable);
        let mut types: Vec<Value> = user["authenticator_types"]
            .as_array()
            .cloned()
            .unwrap_or_default();
        types.retain(|kind| kind.as_u64() != Some(TOTP_TYPE));
        if on {
            types.insert(0, json!(TOTP_TYPE));
        }
        let mfa = !types.is_empty();
        mutable
            .account
            .set_user("authenticator_types", Value::Array(types));
        mutable.account.set_user("mfa_enabled", json!(mfa));
    }

    /// `POST /users/@me/mfa/totp/enable`: the backup codes, and the check's token.
    pub(crate) fn enable_totp(
        &self,
        body: &Value,
        token: Option<&str>,
    ) -> Result<(Value, String), Refused> {
        let invalid_code = || Refused::form_message("code", "INVALID_CODE", "Invalid code.");
        let secret = body["secret"].as_str().unwrap_or_default().to_owned();
        let code = body["code"].as_str().unwrap_or_default();
        let mut mutable = self.lock();
        let now = mutable.settings.clock_ms;
        if !totp_accepts(&secret, code, now) {
            return Err(invalid_code());
        }
        let token = Self::identity(&mut mutable, token, body)?;
        if Self::totp_on(&mutable) {
            return Err(Refused::new(
                400,
                "TWO_FA_ALREADY_ENABLED",
                "Two-factor authentication is already enabled.",
            ));
        }
        mutable.account.totp_secret = Some(secret);
        mutable.admin.sudo.set_has_2fa(true);
        mutable.account.new_backup_codes();
        self.set_totp_type(&mut mutable, true);
        let codes = mutable.account.backup_codes_json();
        self.user_changed(&mutable);
        Ok((codes, token))
    }

    /// `POST /users/@me/mfa/totp/disable`: the check's token.
    pub(crate) fn disable_totp(
        &self,
        body: &Value,
        token: Option<&str>,
    ) -> Result<String, Refused> {
        let code = body["code"].as_str().unwrap_or_default().to_owned();
        let mut mutable = self.lock();
        // The code answers the check unless the body has an answer of its own, or there is no
        // authenticator to check it against.
        let mut proof = body.clone();
        if body.get("mfa_method").is_none()
            && Self::totp_on(&mutable)
            && let Some(fields) = proof.as_object_mut()
        {
            fields.insert("mfa_method".to_owned(), json!("totp"));
            fields.insert("mfa_code".to_owned(), json!(code));
        }
        let answered_by_mfa = proof["mfa_method"].as_str() == Some("totp");
        let token = Self::identity(&mut mutable, token, &proof)?;
        if !Self::totp_on(&mutable) {
            return Err(Refused::new(
                400,
                "TWO_FACTOR_REQUIRED",
                "Two-factor authentication is required.",
            ));
        }
        if !answered_by_mfa {
            let now = mutable.settings.clock_ms;
            if !mutable.account.accepts_code(&code, now, true) {
                return Err(Refused::form_message(
                    "code",
                    "INVALID_CODE",
                    "Invalid code.",
                ));
            }
        }
        mutable.account.totp_secret = None;
        mutable.account.backup_codes.clear();
        mutable.admin.sudo.set_has_2fa(false);
        self.set_totp_type(&mut mutable, false);
        self.user_changed(&mutable);
        Ok(token)
    }

    /// `POST /users/@me/mfa/backup-codes`: the codes, and the check's token.
    pub(crate) fn backup_codes(
        &self,
        body: &Value,
        token: Option<&str>,
    ) -> Result<(Value, String), Refused> {
        let mut mutable = self.lock();
        let token = Self::identity(&mut mutable, token, body)?;
        if body["regenerate"].as_bool() == Some(true) || mutable.account.backup_codes.is_empty() {
            mutable.account.new_backup_codes();
        }
        Ok((mutable.account.backup_codes_json(), token))
    }

    /// `GET /users/@me/mfa/webauthn/credentials`.
    pub(crate) fn passkeys(&self) -> Value {
        Value::Array(self.lock().account.passkeys.clone())
    }

    /// `PATCH /users/@me/mfa/webauthn/credentials/{id}`: the check's token.
    pub(crate) fn rename_passkey(
        &self,
        id: &str,
        body: &Value,
        token: Option<&str>,
    ) -> Result<String, Refused> {
        let name = body["name"]
            .as_str()
            .map(str::trim)
            .filter(|name| (1..=100).contains(&name.chars().count()))
            .ok_or_else(|| Refused::form("name", "STRING_LENGTH_INVALID"))?
            .to_owned();
        let mut mutable = self.lock();
        let token = Self::identity(&mut mutable, token, body)?;
        let passkey = mutable
            .account
            .passkeys
            .iter_mut()
            .find(|passkey| passkey["id"] == json!(id))
            .ok_or_else(unknown_passkey)?;
        passkey["name"] = json!(name);
        Ok(token)
    }

    /// `DELETE /users/@me/mfa/webauthn/credentials/{id}`: the check's token.
    pub(crate) fn delete_passkey(
        &self,
        id: &str,
        body: &Value,
        token: Option<&str>,
    ) -> Result<String, Refused> {
        let mut mutable = self.lock();
        let token = Self::identity(&mut mutable, token, body)?;
        let before = mutable.account.passkeys.len();
        mutable
            .account
            .passkeys
            .retain(|passkey| passkey["id"] != json!(id));
        if mutable.account.passkeys.len() == before {
            return Err(unknown_passkey());
        }
        Ok(token)
    }

    /// `GET /oauth2/@me/authorizations`.
    pub(crate) fn authorizations(&self) -> Value {
        Value::Array(self.lock().account.authorizations.clone())
    }

    /// `POST /oauth2/@me/authorizations/revoke`.
    pub(crate) fn revoke_authorizations(&self, body: &Value) -> Result<(), Refused> {
        let ids = id_list(body, "application_ids", true)?;
        let ids: Vec<Snowflake> = ids
            .iter()
            .map(|id| {
                id.parse()
                    .map_err(|_| Refused::form("application_ids", "INVALID_SNOWFLAKE_FORMAT"))
            })
            .collect::<Result<_, _>>()?;
        self.lock().account.authorizations.retain(|authorization| {
            snowflake(&authorization["application"]["id"]).is_none_or(|id| !ids.contains(&id))
        });
        Ok(())
    }

    /// `POST /users/@me/disable`: no token comes back.
    pub(crate) fn disable_account(&self, body: &Value, token: Option<&str>) -> Result<(), Refused> {
        Self::identity(&mut self.lock(), token, body)?;
        self.end_sessions();
        Ok(())
    }

    /// `POST /users/@me/delete`: the check's token.
    pub(crate) fn delete_account(
        &self,
        body: &Value,
        token: Option<&str>,
    ) -> Result<String, Refused> {
        let owns = self.ready()["guilds"]
            .as_array()
            .into_iter()
            .flatten()
            .any(|guild| snowflake(&guild["properties"]["owner_id"]) == Some(self.me_id));
        let token = Self::identity(&mut self.lock(), token, body)?;
        if owns {
            return Err(Refused::new(
                400,
                "USER_OWNS_GUILDS",
                "This user owns communities.",
            ));
        }
        self.end_sessions();
        Ok(token)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// RFC 6238, appendix B: the SHA-1 seed.
    const SEED: &[u8] = b"12345678901234567890";

    #[test]
    fn rfc_6238_sha1_vectors() {
        for (seconds, code) in [
            (59_u64, "94287082"),
            (1_111_111_109, "07081804"),
            (1_111_111_111, "14050471"),
            (1_234_567_890, "89005924"),
            (2_000_000_000, "69279037"),
            (20_000_000_000, "65353130"),
        ] {
            assert_eq!(hotp(SEED, seconds / 30, 8), code, "T = {seconds}");
        }
    }

    #[test]
    fn base32_is_read_as_the_server_reads_it() {
        assert_eq!(
            base32("GEZDGNBVGY3TQOJQGEZDGNBVGY3TQOJQ").as_deref(),
            Some(SEED)
        );
        assert_eq!(
            base32(" gezd-gnbv gy3t qojq gezd gnbv gy3t qojq== ").as_deref(),
            Some(SEED)
        );
        assert_eq!(base32("GEZ1"), None);
        assert_eq!(base32("  "), None);
    }

    #[test]
    fn the_window_is_one_step_either_side() {
        let secret = "GEZDGNBVGY3TQOJQGEZDGNBVGY3TQOJQ";
        let now: u64 = 1_111_111_109_000;
        for (offset, accepted) in [
            (-60_000_i64, false),
            (-30_000, true),
            (0, true),
            (30_000, true),
            (60_000, false),
        ] {
            let code = totp_code(secret, now.saturating_add_signed(offset)).unwrap();
            assert_eq!(totp_accepts(secret, &code, now), accepted, "{offset}");
        }
        assert!(!totp_accepts(secret, "81804", now));
        assert!(!totp_accepts(secret, "08180a", now));
    }

    #[test]
    fn backup_codes_are_used_once() {
        let mut state = AccountState {
            totp_secret: Some("GEZDGNBVGY3TQOJQGEZDGNBVGY3TQOJQ".to_owned()),
            ..AccountState::default()
        };
        state.new_backup_codes();
        let code = state.backup_codes[2].0.to_uppercase();
        assert!(!state.accepts_code(&code, 0, false));
        assert!(state.accepts_code(&code, 0, true));
        assert!(!state.accepts_code(&code, 0, true));
    }

    #[test]
    fn debug_shows_no_secret() {
        let mut state = AccountState::new(
            BTreeMap::from([("secret-token".to_owned(), PersonaId::FIRST)]),
            vec![json!({"id_hash": "EXAMPLE-SESSION-HASH-1"})],
            Vec::new(),
            Vec::new(),
            Some(0),
        );
        state.totp_secret = Some("GEZDGNBVGY3TQOJQ".to_owned());
        state.new_backup_codes();
        let shown = format!("{state:?}");
        for secret in ["secret-token", "EXAMPLE-SESSION", "GEZD", "DEVKEY", "0001-"] {
            assert!(!shown.contains(secret), "{shown}");
        }
    }
}
