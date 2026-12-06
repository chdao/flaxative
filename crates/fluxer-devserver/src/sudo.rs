//! The identity check ("sudo mode", Server administration spec §3.9) and the two routes that
//! always ask for it, answered as the fork's API does (as of the fork's `main` at `ba98441b`):
//!
//! - the check (`fluxer_api/src/api/auth/services/SudoVerificationService.ts` `verifySudoMode`,
//!   `middleware/SudoModeMiddleware.ts`): a valid `X-Fluxer-Sudo-Mode-JWT` passes; otherwise,
//!   for an account without 2FA, `password` must be the scenario's (`[serveradmin] password`,
//!   else 400 `INVALID_FORM_BODY` on `password`, `INVALID_PASSWORD`); for an account with an
//!   authenticator (`account_has_2fa`), `mfa_method: "totp"` with the scenario's `totp_code`
//!   (else `mfa_code`, `INVALID_MFA_CODE`), the password no longer counting; with neither,
//!   403 `SUDO_MODE_REQUIRED` with `has_mfa` and `methods` (`SudoModeRequiredError`,
//!   `SudoMethods.ts` `deriveSudoMethods`). A success answers with the header, a token valid
//!   for five minutes (`SudoModeService`);
//! - `POST /guilds/{id}/delete` (`GuildBaseController.ts`, `deleteGuild`): the check, then the
//!   owner only (`MISSING_PERMISSIONS`); `GUILD_DELETE {id}`, 204; later `READY`s lack it;
//! - `POST /guilds/{id}/transfer-ownership` (`GuildMemberController.ts`,
//!   `GuildOwnershipService.transferOwnership`): the check, the owner only, the new owner a
//!   member (`UNKNOWN_MEMBER`) and not a bot (`CANNOT_TRANSFER_OWNERSHIP_TO_BOT`); the guild
//!   answers and goes out as `GUILD_UPDATE` with the new `owner_id`.
//!
//! `PATCH /guilds/{id}` asks for the check when `mfa_level` changes (`admin.rs`).
//!
//! One deliberate difference: the real server hands a token back after a password only when
//! the account can hold one (it has an authenticator or a passkey); here every success gets
//! one, so the client's token handling can be exercised without 2FA (Server administration
//! plan, Task 21b). The password and code are compared and never stored or logged.

use std::time::{Duration, Instant};

use fluxer_proto::Snowflake;
use serde_json::{Map, Value, json};

use crate::chat::{Refused, snowflake};
use crate::permissions;
use crate::scenario::World;

/// The header that carries the token both ways.
pub(crate) const SUDO_HEADER: &str = "x-fluxer-sudo-mode-jwt";
/// How long a token stays valid (`SudoModeService`: five minutes).
const TOKEN_LIFETIME: Duration = Duration::from_secs(5 * 60);

/// The identity check's state: the scenario's answers and the tokens handed out.
#[derive(Debug, Default)]
pub(crate) struct SudoState {
    password: String,
    totp_code: String,
    has_2fa: bool,
    /// Tokens handed out, and when each stops being valid.
    tokens: Vec<(String, Instant)>,
    issued: u64,
}

impl SudoState {
    pub(crate) fn new(password: String, totp_code: String, has_2fa: bool) -> Self {
        Self {
            password,
            totp_code,
            has_2fa,
            tokens: Vec::new(),
            issued: 0,
        }
    }

    /// Whether the account has an authenticator.
    pub(crate) fn has_2fa(&self) -> bool {
        self.has_2fa
    }

    pub(crate) fn set_has_2fa(&mut self, has_2fa: bool) {
        self.has_2fa = has_2fa;
    }

    /// `requireSudoMode`: the token the answer carries, or the refusal.
    pub(crate) fn verify(&mut self, token: Option<&str>, body: &Value) -> Result<String, Refused> {
        let now = Instant::now();
        self.tokens.retain(|(_, until)| *until > now);
        if let Some(token) = token
            && self.tokens.iter().any(|(known, _)| known == token)
        {
            return Ok(token.to_owned());
        }
        if self.has_2fa {
            if body["mfa_method"].as_str() == Some("totp") {
                if body["mfa_code"].as_str() != Some(self.totp_code.as_str()) {
                    return Err(Refused::form_message(
                        "mfa_code",
                        "INVALID_MFA_CODE",
                        "Invalid MFA code.",
                    ));
                }
                return Ok(self.issue(now));
            }
        } else if let Some(password) = body["password"].as_str().filter(|p| !p.is_empty()) {
            if password != self.password {
                return Err(Refused::form_message(
                    "password",
                    "INVALID_PASSWORD",
                    "Invalid password.",
                ));
            }
            return Ok(self.issue(now));
        }
        Err(self.required())
    }

    /// A token after an answer checked elsewhere: the account's own authenticator code or a
    /// backup code (Settings plan, Task 6; `account.rs`).
    pub(crate) fn issue_token(&mut self) -> String {
        self.issue(Instant::now())
    }

    /// The password the check takes from now on (`POST /users/@me/password`).
    pub(crate) fn set_password(&mut self, password: String) {
        self.password = password;
    }

    fn issue(&mut self, now: Instant) -> String {
        self.issued += 1;
        let token = format!("devserver-sudo.{}", self.issued);
        self.tokens.push((token.clone(), now + TOKEN_LIFETIME));
        token
    }

    /// `SudoModeRequiredError`: 403 with the methods the account can use.
    fn required(&self) -> Refused {
        let mut data = Map::new();
        data.insert("has_mfa".to_owned(), json!(self.has_2fa));
        data.insert(
            "methods".to_owned(),
            json!({
                "totp": self.has_2fa,
                "webauthn": false,
                "backup_codes": false,
                "email_code": false,
                "password": !self.has_2fa,
                "sso_reauth": false,
            }),
        );
        Refused {
            data: Some(Box::new(data)),
            ..Refused::new(403, "SUDO_MODE_REQUIRED", "Sudo mode is required.")
        }
    }
}

fn missing_permissions() -> Refused {
    Refused::new(
        403,
        "MISSING_PERMISSIONS",
        "You don't have the permissions required to perform this action.",
    )
}

fn unknown_guild() -> Refused {
    Refused::new(404, "UNKNOWN_GUILD", "Community wasn't found.")
}

impl World {
    /// `POST /guilds/{guild}/delete`: the token of the identity check.
    pub(crate) fn delete_guild(
        &self,
        guild: Snowflake,
        body: &Value,
        token: Option<&str>,
    ) -> Result<String, Refused> {
        if !body.is_object() {
            return Err(Refused::form("body", "INVALID_FORMAT"));
        }
        let mut mutable = self.lock();
        let token = mutable.admin.sudo.verify(token, body)?;
        let view = self.admin_guild(&mutable, guild)?;
        if !permissions::is_owner(&view, self.me_id) {
            return Err(missing_permissions());
        }
        mutable.membership.remove_guild(guild);
        mutable.admin.guilds.remove(&guild);
        drop(mutable);
        self.dispatch("GUILD_DELETE", json!({"id": guild.to_string()}));
        Ok(token)
    }

    /// `POST /guilds/{guild}/transfer-ownership`: the guild, and the token of the check.
    pub(crate) fn transfer_ownership(
        &self,
        guild: Snowflake,
        body: &Value,
        token: Option<&str>,
    ) -> Result<(Value, String), Refused> {
        let new_owner = body
            .get("new_owner_id")
            .and_then(snowflake)
            .ok_or_else(|| {
                Refused::form_message(
                    "new_owner_id",
                    "INVALID_SNOWFLAKE_FORMAT",
                    "Invalid snowflake.",
                )
            })?;
        let mut mutable = self.lock();
        let token = mutable.admin.sudo.verify(token, body)?;
        let view = self
            .admin_guild(&mutable, guild)
            .map_err(|_| unknown_guild())?;
        if !permissions::is_owner(&view, self.me_id) {
            return Err(missing_permissions());
        }
        if permissions::member(&view, new_owner).is_none() {
            return Err(Refused::new(
                404,
                "UNKNOWN_MEMBER",
                "Member wasn't found in this community.",
            ));
        }
        if self
            .users
            .get(&new_owner)
            .is_some_and(|user| user["bot"].as_bool() == Some(true))
        {
            return Err(Refused::new(
                400,
                "CANNOT_TRANSFER_OWNERSHIP_TO_BOT",
                "Community ownership can't be transferred to a bot.",
            ));
        }
        let Some(admin) = mutable.admin.guilds.get_mut(&guild) else {
            return Err(unknown_guild());
        };
        admin.properties["owner_id"] = json!(new_owner.to_string());
        let properties = admin.properties.clone();
        drop(mutable);
        self.administration_changed(guild);
        let mut event = properties.clone();
        event["guild_id"] = json!(guild.to_string());
        self.dispatch("GUILD_UPDATE", event);
        Ok((properties, token))
    }

    /// Whether the account has an authenticator from now on.
    pub(crate) fn set_account_has_2fa(&self, has_2fa: bool) {
        self.lock().admin.sudo.set_has_2fa(has_2fa);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn state(has_2fa: bool) -> SudoState {
        SudoState::new("hunter2".to_owned(), "123456".to_owned(), has_2fa)
    }

    #[test]
    fn password_then_token() {
        let mut sudo = state(false);
        let required = sudo.verify(None, &json!({})).unwrap_err();
        assert_eq!(
            (required.status, required.code),
            (403, "SUDO_MODE_REQUIRED")
        );
        let wrong = sudo.verify(None, &json!({"password": "nope"})).unwrap_err();
        assert_eq!(wrong.field, Some(("password", "INVALID_PASSWORD")));
        let token = sudo.verify(None, &json!({"password": "hunter2"})).unwrap();
        assert_eq!(sudo.verify(Some(&token), &json!({})).unwrap(), token);
        assert!(sudo.verify(Some("forged"), &json!({})).is_err());
    }

    #[test]
    fn totp_replaces_the_password() {
        let mut sudo = state(true);
        assert_eq!(
            sudo.verify(None, &json!({"password": "hunter2"}))
                .unwrap_err()
                .code,
            "SUDO_MODE_REQUIRED"
        );
        let wrong = sudo
            .verify(None, &json!({"mfa_method": "totp", "mfa_code": "000000"}))
            .unwrap_err();
        assert_eq!(wrong.field, Some(("mfa_code", "INVALID_MFA_CODE")));
        assert!(
            sudo.verify(None, &json!({"mfa_method": "totp", "mfa_code": "123456"}))
                .is_ok()
        );
    }

    #[test]
    fn tokens_expire() {
        let mut sudo = state(false);
        let token = sudo.verify(None, &json!({"password": "hunter2"})).unwrap();
        for entry in &mut sudo.tokens {
            entry.1 = Instant::now();
        }
        assert!(sudo.verify(Some(&token), &json!({})).is_err());
    }
}
