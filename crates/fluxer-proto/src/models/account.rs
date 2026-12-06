//! The account routes of the Account tab (Settings spec §8.2, §8.3, §8.6, §9.5): password
//! change, recovery kit, disable and delete, the voice activity default.
//!
//! Shapes: `fork:packages/schema/src/domains/user/UserRequestSchemas.ts` (`UserPasswordUpdateRequest`,
//! `VoiceActivitySharingUpdateRequest`), `UserResponseSchemas.ts` (`UserPasswordUpdateResponse`,
//! `RecoveryKitStatusResponse`, `RecoveryKitCreateResponse`, `UserAccountDeleteResponse`),
//! checked against the vendored OpenAPI document.
//!
//! Bodies of the routes that take the identity check's answer and nothing else
//! (`POST /users/@me/recovery-kit`, `POST /users/@me/disable`, `POST /users/@me/delete`) are a
//! plain [`SudoVerification`]; the web client sends `{}` on a first try.
//!
//! Every type here that holds a password, a token, a key or a session hash prints its name
//! only in `Debug`, and those values are [`SecretString`]s (Settings spec §13.1).

use std::fmt;

use secrecy::SecretString;
use serde::{Deserialize, Serialize};

use super::SudoVerification;
use crate::Timestamp;

/// `POST /users/@me/password`: the new password is 8 to 256 characters
/// (`UserValidators.ts:115-120`).
pub const PASSWORD_MIN: usize = 8;
/// See [`PASSWORD_MIN`].
pub const PASSWORD_MAX: usize = 256;

/// Body of `POST /users/@me/password` (`UserPasswordUpdateRequest`), on a username instance.
/// The identity check's answer goes in `sudo`.
#[derive(Clone, Serialize, Deserialize)]
pub struct PasswordChangeRequest {
    #[serde(with = "secret_string")]
    pub new_password: SecretString,
    #[serde(flatten)]
    pub sudo: SudoVerification,
}

impl fmt::Debug for PasswordChangeRequest {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str("PasswordChangeRequest")
    }
}

/// Answer of `POST /users/@me/password` (`UserPasswordUpdateResponse`): every other session
/// is ended, the recovery kit is deleted, and this is the token of the new session that
/// replaces the old one everywhere (Settings spec §8.2).
#[derive(Clone, Serialize, Deserialize)]
pub struct PasswordChangeResponse {
    /// Sent as the raw `Authorization` header value from now on.
    #[serde(with = "secret_string")]
    pub token: SecretString,
    /// The new session's hash, as `GET /auth/sessions` lists it.
    #[serde(with = "secret_string")]
    pub auth_session_id_hash: SecretString,
}

impl fmt::Debug for PasswordChangeResponse {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str("PasswordChangeResponse")
    }
}

/// Answer of `GET /users/@me/recovery-kit` (`RecoveryKitStatusResponse`).
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct RecoveryKitStatus {
    #[serde(default)]
    pub has_recovery_kit: bool,
    /// Always sent; `null` without a kit.
    #[serde(default)]
    pub created_at: Option<Timestamp>,
}

/// Answer of `POST /users/@me/recovery-kit` (`RecoveryKitCreateResponse`): the key exists only
/// in this answer (20 random bytes shown as groups of four, `RecoveryKitUtils.ts:50-53`).
#[derive(Clone, Serialize, Deserialize)]
pub struct RecoveryKit {
    #[serde(with = "secret_string")]
    pub recovery_key: SecretString,
    pub created_at: Timestamp,
}

impl fmt::Debug for RecoveryKit {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str("RecoveryKit")
    }
}

/// Answer of `POST /users/@me/delete` (`UserAccountDeleteResponse`) on the upstream server.
/// The fork the instance runs answers 204 with no body (its OpenAPI document), so the caller
/// reads an empty body as `AccountDeleteResponse::default()`.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct AccountDeleteResponse {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub pending_deletion_at: Option<Timestamp>,
}

/// Body of `PUT /users/@me/settings/voice-activity-sharing`
/// (`VoiceActivitySharingUpdateRequest`); answered by the whole `UserPrivate`. One change per
/// 24 hours; a second one is refused with
/// [`crate::errors::validation::VOICE_ACTIVITY_SHARING_ON_COOLDOWN`].
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct VoiceActivitySharingRequest {
    pub share_voice_activity: bool,
}

/// Serde for a [`SecretString`] that travels as a plain JSON string. `secrecy` is built
/// without its `serde` feature, so the conversion is spelt out here; the value is exposed
/// only to the serializer.
pub(crate) mod secret_string {
    use secrecy::{ExposeSecret, SecretString};
    use serde::{Deserialize, Deserializer, Serializer};

    pub(crate) fn serialize<S: Serializer>(
        value: &SecretString,
        serializer: S,
    ) -> Result<S::Ok, S::Error> {
        serializer.serialize_str(value.expose_secret())
    }

    pub(crate) fn deserialize<'de, D: Deserializer<'de>>(
        deserializer: D,
    ) -> Result<SecretString, D::Error> {
        String::deserialize(deserializer).map(SecretString::from)
    }
}
