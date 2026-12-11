//! What the runtime carries out for the Account tab, Security, Devices and Authorized apps
//! (Settings plan, Task 14; spec §8):
//!
//! | Asked for | Carried out with |
//! |---|---|
//! | `ChangePassword` | `POST /users/@me/password`; the new token goes to the [`TokenSink`], which swaps it in (the API client, the keyring, the gateway, in that order, `runtime.rs`); the store hears only `PasswordChanged` |
//! | `FetchRecoveryKitStatus`, `CreateRecoveryKit` | `GET`, `POST /users/@me/recovery-kit` |
//! | `FetchSessions`, `LogoutSessions` | `GET /auth/sessions`, `POST /auth/sessions/logout` |
//! | `EnableTotp`, `DisableTotp`, `FetchBackupCodes` | `POST /users/@me/mfa/…`; enabling sends the secret [`TotpSecret`] holds |
//! | `FetchPasskeys`, `RenamePasskey`, `DeletePasskey` | `…/mfa/webauthn/credentials[/{id}]` |
//! | `FetchAuthorizations`, `RevokeAuthorizations` | `/oauth2/@me/authorizations[/revoke]` |
//! | `DisableAccount`, `DeleteAccount` | `POST /users/@me/{disable,delete}`; the store then ends the session as "Log out" does, its `ClearToken` emptying the keyring entry |
//! | `SettingsCommand::PrepareTotpSecret` | twenty random bytes, Base32 ([`prepare_totp`]), kept in [`TotpSecret`] until `ForgetTotpSecret`; the store gets only the `otpauth://` text |
//! | `SettingsCommand::DropSudoToken` | the held sudo token is dropped (`SudoTokens::end_session`) |
//!
//! Every call is sent once and not shown to `--record` (`fluxer-api`). Nothing here logs a
//! request, an answer, a password, a code, the secret, a key, a token, a session hash or an
//! address: the requests' and answers' types print their names only, and the only lines
//! logged are fixed texts.

use std::fmt;
use std::sync::{Arc, Mutex, PoisonError};

use flaxative_core::admin::SudoAnswer;
use flaxative_core::settings::SettingsCommand;
use flaxative_core::{ApiRequest, ApiResult, CoreEvent, EffectId, GatewayState};
use flaxative_i18n::{msg, t};
use fluxer_api::{ApiClient, ApiError};
use fluxer_proto::models::{
    BackupCodesRequest, LogoutSessionsRequest, PasskeyRenameRequest, PasswordChangeRequest,
    RevokeAuthorizationsRequest, SudoVerification, TotpDisableRequest, TotpEnableRequest,
};
use secrecy::{ExposeSecret, SecretString};
use url::Url;

use crate::admin_rt::{SudoScope, SudoTokens};

/// How many random bytes an authenticator secret has (`AuthMfaUtils.ts` `getRandomBytes`).
pub const TOTP_SECRET_BYTES: usize = 20;

/// RFC 4648 Base32, as `AuthMfaUtils.ts` `TOTP_ALPHABET`.
const BASE32: &[u8; 32] = b"ABCDEFGHIJKLMNOPQRSTUVWXYZ234567";

/// Takes the new session token of a password change, before the store hears of it.
pub type TokenSink = Arc<dyn Fn(SecretString) + Send + Sync>;

/// The authenticator secret prepared for the set-up modal, in memory only, shared by the
/// executor (which prepares and forgets it) and the requests in flight (which send it).
#[derive(Clone, Default)]
pub struct TotpSecret(Arc<Mutex<Option<SecretString>>>);

impl fmt::Debug for TotpSecret {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str("TotpSecret")
    }
}

impl TotpSecret {
    fn lock(&self) -> std::sync::MutexGuard<'_, Option<SecretString>> {
        self.0.lock().unwrap_or_else(PoisonError::into_inner)
    }

    /// The secret held, if any.
    #[must_use]
    pub fn get(&self) -> Option<SecretString> {
        self.lock().clone()
    }

    fn set(&self, secret: Option<SecretString>) {
        *self.lock() = secret;
    }
}

/// What a request of this module works with besides the client and the sudo token.
#[derive(Clone)]
pub struct AccountScope {
    /// The secret `EnableTotp` sends.
    pub totp: TotpSecret,
    /// Where the token of a password change goes; `None`: it is dropped (and the client
    /// would be signed out by the server at the next request).
    pub token: Option<TokenSink>,
}

impl fmt::Debug for AccountScope {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str("AccountScope")
    }
}

/// The runtime's side of [`SettingsCommand`]s: the prepared secret.
#[derive(Debug, Default)]
pub struct AccountRuntime {
    totp: TotpSecret,
}

impl AccountRuntime {
    /// The scope a request is carried out in, giving the token of a password change to
    /// `token`.
    #[must_use]
    pub fn scope(&self, token: Option<TokenSink>) -> AccountScope {
        AccountScope {
            totp: self.totp.clone(),
            token,
        }
    }

    /// Carries out `command`; the answer for the store, if there is one.
    pub fn execute(&self, command: SettingsCommand, sudo: &SudoTokens) -> Option<ApiResult> {
        match command {
            SettingsCommand::PrepareTotpSecret { issuer, account } => {
                let (secret, otpauth) = prepare_totp(&issuer, &account.0);
                self.totp.set(Some(secret));
                tracing::debug!("an authenticator secret is prepared");
                Some(ApiResult::TotpSecretPrepared { otpauth })
            }
            SettingsCommand::ForgetTotpSecret => {
                self.totp.set(None);
                None
            }
            SettingsCommand::DropSudoToken => {
                sudo.end_session();
                tracing::debug!("the sudo token is dropped: the account's methods changed");
                None
            }
            // The runtime gives it to `desktop_rt.rs` (#1226); nothing of the account's.
            SettingsCommand::CollectDiagnostics => None,
        }
    }

    /// The session ended: the prepared secret goes.
    pub fn end_session(&self) {
        self.totp.set(None);
    }

    /// The secret held (tests).
    #[doc(hidden)]
    #[must_use]
    pub fn totp_secret(&self) -> Option<SecretString> {
        self.totp.get()
    }
}

/// A new authenticator secret ([`TOTP_SECRET_BYTES`] random bytes, Base32 without padding,
/// `generateTotpSecret`) and its `otpauth://totp/<issuer>:<account>?secret=…&issuer=…` text
/// (`encodeTotpSecretAsURL`).
///
/// # Panics
///
/// The system has no source of random bytes (as `uuid`'s `new_v4` would).
#[must_use]
pub fn prepare_totp(issuer: &str, account: &str) -> (SecretString, SecretString) {
    let mut bytes = [0_u8; TOTP_SECRET_BYTES];
    getrandom::fill(&mut bytes).expect("the system's random source");
    let secret = base32(&bytes);
    bytes.fill(0);
    let mut otpauth = format!(
        "otpauth://totp/{}:{}?secret=",
        uri_component(issuer),
        uri_component(account)
    );
    otpauth.push_str(&secret);
    otpauth.push_str("&issuer=");
    otpauth.extend(url::form_urlencoded::byte_serialize(issuer.as_bytes()));
    (SecretString::from(secret), SecretString::from(otpauth))
}

/// Base32 without padding, as `encodeTotpKey`.
#[must_use]
pub fn base32(bytes: &[u8]) -> String {
    let mut out = String::with_capacity(bytes.len().div_ceil(5) * 8);
    let mut value: u32 = 0;
    let mut bits = 0;
    for byte in bytes {
        value = (value << 8) | u32::from(*byte);
        bits += 8;
        while bits >= 5 {
            out.push(char::from(BASE32[((value >> (bits - 5)) & 31) as usize]));
            bits -= 5;
        }
        value &= (1 << bits) - 1;
    }
    if bits > 0 {
        out.push(char::from(BASE32[((value << (5 - bits)) & 31) as usize]));
    }
    out
}

/// `encodeURIComponent`.
fn uri_component(text: &str) -> String {
    let mut out = String::with_capacity(text.len());
    for byte in text.bytes() {
        if byte.is_ascii_alphanumeric() || b"-_.!~*'()".contains(&byte) {
            out.push(char::from(byte));
        } else {
            out.push_str(&format!("%{byte:02X}"));
        }
    }
    out
}

/// Whether [`perform`] carries `req` out.
#[must_use]
pub fn handles(req: &ApiRequest) -> bool {
    matches!(
        req,
        ApiRequest::ChangePassword { .. }
            | ApiRequest::FetchRecoveryKitStatus
            | ApiRequest::CreateRecoveryKit { .. }
            | ApiRequest::FetchSessions
            | ApiRequest::LogoutSessions { .. }
            | ApiRequest::EnableTotp { .. }
            | ApiRequest::DisableTotp { .. }
            | ApiRequest::FetchBackupCodes { .. }
            | ApiRequest::FetchPasskeys
            | ApiRequest::RenamePasskey { .. }
            | ApiRequest::DeletePasskey { .. }
            | ApiRequest::FetchAuthorizations
            | ApiRequest::RevokeAuthorizations { .. }
            | ApiRequest::DisableAccount { .. }
            | ApiRequest::DeleteAccount { .. }
    )
}

/// The identity check's fields for the body: the answer's, or none on a first try.
fn verification(answer: Option<SudoAnswer>) -> SudoVerification {
    answer
        .map(SudoAnswer::into_verification)
        .unwrap_or_default()
}

/// Sends a sudo-capable call with the held token, keeps the token its answer carries, and
/// drops the held one on `SUDO_MODE_REQUIRED`.
macro_rules! with_sudo {
    ($sudo:expr, $client:expr, |$api:ident| $call:expr) => {{
        let $api = $sudo.client($client);
        let answered = $call.await.inspect_err(|error| $sudo.failed(error))?;
        $sudo.received(answered.token);
        answered.value
    }};
}

/// Makes the REST call for one of the account's requests ([`handles`]), once. Any other
/// request fails with 501 `CLIENT_NOT_WIRED` without calling the server.
///
/// # Errors
///
/// The server's refusal or the transport's failure, as `fluxer-api` reports it (never with a
/// value of the body); `EnableTotp` without a prepared secret fails without calling the
/// server.
pub async fn perform(
    client: &ApiClient,
    sudo: &SudoScope,
    account: &AccountScope,
    req: ApiRequest,
) -> Result<ApiResult, ApiError> {
    Ok(match req {
        ApiRequest::ChangePassword {
            new_password,
            sudo: answer,
        } => {
            let request = PasswordChangeRequest {
                new_password,
                sudo: verification(answer),
            };
            let changed = with_sudo!(sudo, client, |api| api.change_password(&request));
            drop(request);
            match &account.token {
                Some(sink) => sink(changed.token),
                None => tracing::warn!("a password change's new token had nowhere to go"),
            }
            ApiResult::PasswordChanged
        }
        ApiRequest::FetchRecoveryKitStatus => {
            ApiResult::RecoveryKitStatus(client.recovery_kit_status().await?)
        }
        ApiRequest::CreateRecoveryKit { sudo: answer } => {
            let request = verification(answer);
            ApiResult::RecoveryKitCreated(
                with_sudo!(sudo, client, |api| api.create_recovery_kit(&request))
            )
        }
        ApiRequest::FetchSessions => ApiResult::Sessions(client.sessions().await?),
        ApiRequest::LogoutSessions {
            session_id_hashes,
            sudo: answer,
        } => {
            let request = LogoutSessionsRequest {
                session_id_hashes: session_id_hashes.0,
                sudo: verification(answer),
            };
            with_sudo!(sudo, client, |api| api.logout_sessions(&request));
            ApiResult::SessionsLoggedOut
        }
        ApiRequest::EnableTotp { code, sudo: answer } => {
            let Some(secret) = account.totp.get() else {
                return Err(ApiError::Http {
                    status: 400,
                    code: None,
                    message: t(msg!("Open the set-up again: the secret is gone.")).to_owned(),
                });
            };
            let request = TotpEnableRequest {
                secret,
                code,
                sudo: verification(answer),
            };
            ApiResult::TotpEnabled(with_sudo!(sudo, client, |api| api.enable_totp(&request)))
        }
        ApiRequest::DisableTotp { code, sudo: answer } => {
            let request = TotpDisableRequest {
                code,
                sudo: verification(answer),
            };
            with_sudo!(sudo, client, |api| api.disable_totp(&request));
            ApiResult::TotpDisabled
        }
        ApiRequest::FetchBackupCodes {
            regenerate,
            sudo: answer,
        } => {
            let request = BackupCodesRequest {
                regenerate,
                sudo: verification(answer),
            };
            ApiResult::BackupCodes(with_sudo!(sudo, client, |api| api.backup_codes(&request)))
        }
        ApiRequest::FetchPasskeys => ApiResult::Passkeys(client.passkeys().await?),
        ApiRequest::RenamePasskey {
            id,
            name,
            sudo: answer,
        } => {
            let request = PasskeyRenameRequest {
                name: name.0,
                sudo: verification(answer),
            };
            with_sudo!(sudo, client, |api| api.rename_passkey(&id.0, &request));
            ApiResult::PasskeyRenamed { id }
        }
        ApiRequest::DeletePasskey { id, sudo: answer } => {
            let request = verification(answer);
            with_sudo!(sudo, client, |api| api.delete_passkey(&id.0, &request));
            ApiResult::PasskeyDeleted { id }
        }
        ApiRequest::FetchAuthorizations => {
            ApiResult::Authorizations(client.authorizations().await?)
        }
        ApiRequest::RevokeAuthorizations { application_ids } => {
            let request = RevokeAuthorizationsRequest { application_ids };
            client.revoke_authorizations(&request).await?;
            ApiResult::AuthorizationsRevoked {
                application_ids: request.application_ids,
            }
        }
        ApiRequest::DisableAccount { sudo: answer } => {
            let request = verification(answer);
            with_sudo!(sudo, client, |api| api.disable_account(&request));
            ApiResult::AccountDisabled
        }
        ApiRequest::DeleteAccount { sudo: answer } => {
            let request = verification(answer);
            ApiResult::AccountDeleted(with_sudo!(sudo, client, |api| api.delete_account(&request)))
        }
        _ => {
            return Err(ApiError::Http {
                status: 501,
                code: Some("CLIENT_NOT_WIRED".to_owned()),
                message: "not an account request".to_owned(),
            });
        }
    })
}

/// Whether `a` and `b` hold the same token.
fn same_secret(a: &SecretString, b: &SecretString) -> bool {
    a.expose_secret() == b.expose_secret()
}

/// The token swap after a password change (spec §8.2), as the executor keeps it. The store
/// keeps the old token (the new one never reaches it); from the swap on, every use of the
/// old token by the runtime (the API client, the gateway) uses the new one instead, until
/// the store's token is another one (a logout, another login).
#[derive(Default)]
pub(crate) struct TokenSwap {
    /// The store's token and the one used in its place.
    replaced: Option<(SecretString, SecretString)>,
    /// The `ChangePassword` request in flight.
    in_flight: Option<EffectId>,
    /// The gateway's `AuthFailed` of connection number `.0`, held while a password change
    /// is in flight: the server refuses the old token as soon as it has changed the
    /// password, before its answer arrives.
    held: Option<(u64, CoreEvent)>,
    /// Where the store last asked the gateway to connect, and `e2ee_capable`.
    pub(crate) gateway: Option<(Url, bool)>,
}

impl fmt::Debug for TokenSwap {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("TokenSwap")
            .field("replaced", &self.replaced.is_some())
            .field("in_flight", &self.in_flight)
            .finish_non_exhaustive()
    }
}

impl TokenSwap {
    /// The token to use for `token`: the new one in place of the replaced one.
    pub(crate) fn token(&self, token: SecretString) -> SecretString {
        match &self.replaced {
            Some((old, new)) if same_secret(old, &token) => new.clone(),
            _ => token,
        }
    }

    /// The new token, while the store's is the one it replaced.
    pub(crate) fn current(&self, store: Option<&SecretString>) -> Option<SecretString> {
        let store = store?;
        self.replaced
            .as_ref()
            .filter(|(old, _)| same_secret(old, store))
            .map(|(_, new)| new.clone())
    }

    /// `ChangePassword` `id` is on its way.
    pub(crate) fn sent(&mut self, id: EffectId) {
        self.in_flight = Some(id);
    }

    /// Whether the gateway's `event` of connection `generation` is held: an `AuthFailed`
    /// while a password change is in flight.
    pub(crate) fn hold(&mut self, generation: u64, event: &CoreEvent) -> bool {
        let held = self.in_flight.is_some()
            && matches!(event, CoreEvent::GatewayState(GatewayState::AuthFailed));
        if held {
            self.held = Some((generation, event.clone()));
        }
        held
    }

    /// Request `id` failed: when it was the password change, the held gateway event, to
    /// hand on after all (the old token is still the session's).
    pub(crate) fn failed(&mut self, id: EffectId) -> Option<(u64, CoreEvent)> {
        if self.in_flight != Some(id) {
            return None;
        }
        self.in_flight = None;
        self.held.take()
    }

    /// The password changed: `new` replaces the store's `old` from now on.
    pub(crate) fn begin(&mut self, old: SecretString, new: SecretString) {
        self.in_flight = None;
        self.held = None;
        self.replaced = Some((old, new));
    }

    /// The store's token changed (a logout, another login): a password change still on its
    /// way belongs to the session that ended, and so does what it held.
    pub(crate) fn session_changed(&mut self) {
        self.in_flight = None;
        self.held = None;
    }

    /// After every event: the swap ends when the store's token is no longer the replaced
    /// one.
    pub(crate) fn follow(&mut self, store: Option<&SecretString>) {
        if self
            .replaced
            .as_ref()
            .is_some_and(|(old, _)| store.is_none_or(|store| !same_secret(old, store)))
        {
            self.replaced = None;
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn base32_is_rfc_4648_without_padding() {
        assert_eq!(base32(b""), "");
        assert_eq!(base32(b"f"), "MY");
        assert_eq!(base32(b"fo"), "MZXQ");
        assert_eq!(base32(b"foo"), "MZXW6");
        assert_eq!(base32(b"foob"), "MZXW6YQ");
        assert_eq!(base32(b"fooba"), "MZXW6YTB");
        assert_eq!(base32(b"foobar"), "MZXW6YTBOI");
        assert_eq!(base32(&[0xff; 20]), "7".repeat(32));
    }

    #[test]
    fn otpauth_is_the_originals_url() {
        let (secret, otpauth) = prepare_totp("Fluxer", "charlie#0001");
        let secret = secret.expose_secret();
        assert_eq!(secret.len(), 32);
        assert_eq!(
            otpauth.expose_secret(),
            format!("otpauth://totp/Fluxer:charlie%230001?secret={secret}&issuer=Fluxer")
        );
        let (_, spaced) = prepare_totp("My Instance", "a b");
        assert!(
            spaced
                .expose_secret()
                .starts_with("otpauth://totp/My%20Instance:a%20b?secret=")
        );
        assert!(spaced.expose_secret().ends_with("&issuer=My+Instance"));
    }

    #[test]
    fn the_swap_maps_the_old_token_until_the_store_has_another() {
        let old = SecretString::from("old-token");
        let new = SecretString::from("new-token");
        let mut swap = TokenSwap::default();
        assert_eq!(swap.token(old.clone()).expose_secret(), "old-token");
        swap.sent(EffectId(7));
        let auth_failed = CoreEvent::GatewayState(GatewayState::AuthFailed);
        assert!(swap.hold(3, &auth_failed));
        assert!(swap.failed(EffectId(8)).is_none());
        assert!(matches!(swap.failed(EffectId(7)), Some((3, _))));
        assert!(!swap.hold(3, &auth_failed), "nothing in flight");
        swap.sent(EffectId(9));
        swap.session_changed();
        assert!(
            !swap.hold(4, &auth_failed),
            "the session that sent it ended"
        );
        swap.begin(old.clone(), new);
        assert!(!format!("{swap:?}").contains("-token"));
        assert_eq!(swap.token(old.clone()).expose_secret(), "new-token");
        assert_eq!(
            swap.current(Some(&old)).expect("swapped").expose_secret(),
            "new-token"
        );
        swap.follow(Some(&old));
        assert!(swap.current(Some(&old)).is_some());
        swap.follow(None);
        assert_eq!(swap.token(old).expose_secret(), "old-token");
    }

    #[test]
    fn the_secret_is_kept_until_forgotten_and_never_printed() {
        let runtime = AccountRuntime::default();
        let sudo = SudoTokens::new();
        let answer = runtime.execute(
            SettingsCommand::PrepareTotpSecret {
                issuer: "Fluxer".to_owned(),
                account: flaxative_core::settings::Private("charlie".to_owned()),
            },
            &sudo,
        );
        assert!(matches!(answer, Some(ApiResult::TotpSecretPrepared { .. })));
        let secret = runtime.totp_secret().expect("kept");
        let printed = format!("{runtime:?} {:?} {answer:?}", runtime.scope(None));
        assert!(!printed.contains(secret.expose_secret()));
        assert!(
            runtime
                .execute(SettingsCommand::ForgetTotpSecret, &sudo)
                .is_none()
        );
        assert!(runtime.totp_secret().is_none());
    }
}
