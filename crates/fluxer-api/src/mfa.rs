//! Two-factor authentication, backup codes and passkeys (Settings spec §8.5;
//! `api/user/controllers/UserAuthController.ts:66-149,390-515`).
//!
//! A wrong code on the TOTP routes is `ApiError::Http { status: 400, code: "INVALID_CODE" }`,
//! not an identity-check failure (`is_sudo_verification_failure` is false for it).

use fluxer_proto::models::{
    BackupCodes, BackupCodesRequest, Passkey, PasskeyRenameRequest, SudoVerification,
    TotpDisableRequest, TotpEnableRequest,
};
use reqwest::Method;

use crate::client::{ApiClient, Sudo};
use crate::error::Result;

impl ApiClient {
    /// `POST /users/@me/mfa/totp/enable`, sudo-capable: `{secret, code}` and the identity
    /// check's answer. Answers the ten new backup codes. Already on is `TWO_FA_ALREADY_ENABLED`.
    pub async fn enable_totp(&self, req: &TotpEnableRequest) -> Result<Sudo<BackupCodes>> {
        let request = self
            .sudo_request(Method::POST, self.api_url("/users/@me/mfa/totp/enable"))
            .json(req);
        self.quiet_sudo_json(request).await
    }

    /// `POST /users/@me/mfa/totp/disable` (204), sudo-capable: `{code}`, an authenticator or
    /// backup code, which the server also takes as the identity proof.
    pub async fn disable_totp(&self, req: &TotpDisableRequest) -> Result<Sudo<()>> {
        let request = self
            .sudo_request(Method::POST, self.api_url("/users/@me/mfa/totp/disable"))
            .json(req);
        self.quiet_sudo_empty(request).await
    }

    /// `POST /users/@me/mfa/backup-codes`, sudo-capable: `{regenerate}`; the current codes, or
    /// ten new ones.
    pub async fn backup_codes(&self, req: &BackupCodesRequest) -> Result<Sudo<BackupCodes>> {
        let request = self
            .sudo_request(Method::POST, self.api_url("/users/@me/mfa/backup-codes"))
            .json(req);
        self.quiet_sudo_json(request).await
    }

    /// `GET /users/@me/mfa/webauthn/credentials`: the account's passkeys.
    pub async fn passkeys(&self) -> Result<Vec<Passkey>> {
        let request = self.request(
            Method::GET,
            self.api_url("/users/@me/mfa/webauthn/credentials"),
        );
        self.quiet_json(request).await
    }

    /// `PATCH /users/@me/mfa/webauthn/credentials/{id}` (204), sudo-capable: renames the
    /// passkey `id` (`Passkey::id`, one path segment, percent-encoded).
    pub async fn rename_passkey(&self, id: &str, req: &PasskeyRenameRequest) -> Result<Sudo<()>> {
        let request = self
            .sudo_request(Method::PATCH, passkey_url(self, id))
            .json(req);
        self.quiet_sudo_empty(request).await
    }

    /// `DELETE /users/@me/mfa/webauthn/credentials/{id}` (204), sudo-capable (`{}` on a first
    /// try). Deleting the last passkey also clears the passkey second factor.
    pub async fn delete_passkey(&self, id: &str, sudo: &SudoVerification) -> Result<Sudo<()>> {
        let request = self
            .sudo_request(Method::DELETE, passkey_url(self, id))
            .json(sudo);
        self.quiet_sudo_empty(request).await
    }
}

/// `/users/@me/mfa/webauthn/credentials/{id}`, the id percent-encoded as one path segment so
/// a server value can never change the path.
fn passkey_url(api: &ApiClient, id: &str) -> String {
    let mut url = api.api_url("/users/@me/mfa/webauthn/credentials/");
    for byte in id.bytes() {
        if byte.is_ascii_alphanumeric() || matches!(byte, b'-' | b'_' | b'.' | b'~') {
            url.push(char::from(byte));
        } else {
            url.push_str(&format!("%{byte:02X}"));
        }
    }
    url
}
