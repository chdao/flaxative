//! Two-factor authentication, backup codes, passkeys and the identity check's refusal
//! (Settings spec §8.1, §8.5).
//!
//! Shapes: `fork:packages/schema/src/domains/auth/AuthSchemas.ts` (`EnableMfaTotpRequest`,
//! `DisableTotpRequest`, `MfaBackupCodesRequest`, `MfaBackupCodesResponse`,
//! `WebAuthnCredentialResponse`, `WebAuthnCredentialUpdateRequest`),
//! `fork:packages/errors/src/domains/auth/SudoModeRequiredError.ts`, checked against the
//! vendored OpenAPI document.
//!
//! `DELETE /users/@me/mfa/webauthn/credentials/{id}` takes a plain [`SudoVerification`].
//! Every type that holds a secret, a code, or a passkey's id or name prints its name only in
//! `Debug` (Settings spec §13.1).

use std::fmt;

use secrecy::SecretString;
use serde::{Deserialize, Serialize};

use super::SudoVerification;
use super::account::secret_string;
use crate::Timestamp;

/// A passkey's name is 1 to 100 characters (`WebAuthnCredentialUpdateRequest`).
pub const PASSKEY_NAME_MAX: usize = 100;

/// Body of `POST /users/@me/mfa/totp/enable` (`EnableMfaTotpRequest`): the secret the client
/// generated (Base32 without padding) and the first code from the authenticator. Answered by
/// [`BackupCodes`].
#[derive(Clone, Serialize, Deserialize)]
pub struct TotpEnableRequest {
    #[serde(with = "secret_string")]
    pub secret: SecretString,
    #[serde(with = "secret_string")]
    pub code: SecretString,
    #[serde(flatten)]
    pub sudo: SudoVerification,
}

impl fmt::Debug for TotpEnableRequest {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str("TotpEnableRequest")
    }
}

/// Body of `POST /users/@me/mfa/totp/disable` (`DisableTotpRequest`): an authenticator or
/// backup code, which is also the identity proof. Answered by 204.
#[derive(Clone, Serialize, Deserialize)]
pub struct TotpDisableRequest {
    #[serde(with = "secret_string")]
    pub code: SecretString,
    #[serde(flatten)]
    pub sudo: SudoVerification,
}

impl fmt::Debug for TotpDisableRequest {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str("TotpDisableRequest")
    }
}

/// Body of `POST /users/@me/mfa/backup-codes` (`MfaBackupCodesRequest`): `regenerate: false`
/// lists the current codes, `true` replaces them. Answered by [`BackupCodes`].
#[derive(Clone, Serialize, Deserialize)]
pub struct BackupCodesRequest {
    pub regenerate: bool,
    #[serde(flatten)]
    pub sudo: SudoVerification,
}

impl fmt::Debug for BackupCodesRequest {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str("BackupCodesRequest")
    }
}

/// Answer of the TOTP enable and backup-code routes (`MfaBackupCodesResponse`): ten codes of
/// the form `xxxx-xxxx`, shown once.
#[derive(Clone, Default, Serialize, Deserialize)]
pub struct BackupCodes {
    #[serde(default)]
    pub backup_codes: Vec<BackupCode>,
}

impl fmt::Debug for BackupCodes {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str("BackupCodes")
    }
}

/// One entry of [`BackupCodes`].
#[derive(Clone, Serialize, Deserialize)]
pub struct BackupCode {
    #[serde(with = "secret_string")]
    pub code: SecretString,
    /// Already used once; it cannot be used again.
    #[serde(default)]
    pub consumed: bool,
}

impl fmt::Debug for BackupCode {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str("BackupCode")
    }
}

/// One entry of `GET /users/@me/mfa/webauthn/credentials` (`WebAuthnCredentialResponse`).
#[derive(Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Passkey {
    /// The credential id: the path segment of the rename and delete routes.
    pub id: String,
    pub name: String,
    pub created_at: Timestamp,
    /// Always sent; `null` when never used.
    #[serde(default)]
    pub last_used_at: Option<Timestamp>,
    /// The relying party the passkey belongs to. Always sent; read as `None` if missing.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub rp_id: Option<String>,
}

impl fmt::Debug for Passkey {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str("Passkey")
    }
}

/// Body of `PATCH /users/@me/mfa/webauthn/credentials/{id}`
/// (`WebAuthnCredentialUpdateRequest`): 1 to [`PASSKEY_NAME_MAX`] characters. Answered by 204.
#[derive(Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct PasskeyRenameRequest {
    pub name: String,
    #[serde(flatten)]
    pub sudo: SudoVerification,
}

impl fmt::Debug for PasskeyRenameRequest {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str("PasskeyRenameRequest")
    }
}

/// The body of a 403 [`crate::errors::SUDO_MODE_REQUIRED`] refusal
/// (`SudoModeRequiredError.ts`): which answers the identity check accepts for this account.
/// [`crate::errors::ApiErrorBody`] reads the same body without `has_mfa` and `methods`.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct SudoModeRequired {
    #[serde(default)]
    pub code: String,
    #[serde(default)]
    pub message: String,
    /// The account can answer with a second factor (then the password is not accepted).
    #[serde(default)]
    pub has_mfa: bool,
    #[serde(default)]
    pub methods: SudoMethods,
}

/// [`SudoModeRequired::methods`] (`SudoModeMethods`). Absent members read as `false`.
#[expect(
    clippy::struct_excessive_bools,
    reason = "the wire object is six independent booleans"
)]
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct SudoMethods {
    #[serde(default)]
    pub totp: bool,
    #[serde(default)]
    pub webauthn: bool,
    #[serde(default)]
    pub backup_codes: bool,
    #[serde(default)]
    pub email_code: bool,
    #[serde(default)]
    pub password: bool,
    #[serde(default)]
    pub sso_reauth: bool,
}
