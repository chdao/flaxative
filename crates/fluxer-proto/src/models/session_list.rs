//! The account's sessions, the Devices page (Settings spec §8.4).
//!
//! Shapes: `fork:packages/schema/src/domains/auth/AuthSchemas.ts:114-119,292-318,641`
//! (`AuthSessionResponse`, `LogoutAuthSessionsWithVerificationRequest`), checked against the
//! vendored OpenAPI document.
//!
//! A session's hash, address, location and client description are personal data: none of the
//! types here prints anything but its name in `Debug` (Settings spec §13.1), and the list is
//! never written to disk.

use std::fmt;

use serde::{Deserialize, Deserializer, Serialize, Serializer};

use super::{SudoVerification, null_to_default};
use crate::Timestamp;

/// `POST /auth/sessions/logout` takes at most 100 hashes.
pub const LOGOUT_SESSIONS_MAX: usize = 100;

/// One entry of `GET /auth/sessions` (`AuthSessionResponse`).
#[derive(Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct AuthSession {
    /// Base64url hash of the session id; what [`LogoutSessionsRequest`] names.
    pub id_hash: String,
    /// What the client reported when it signed in; may be absent or `null`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub client_info: Option<SessionClientInfo>,
    /// Partly redacted address. Always sent; may be `null`.
    #[serde(default)]
    pub masked_ip: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub approx_last_used_at: Option<Timestamp>,
    /// This is the session making the request.
    #[serde(default)]
    pub current: bool,
}

impl fmt::Debug for AuthSession {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str("AuthSession")
    }
}

/// [`AuthSession::client_info`]. Every member but `device` may be absent or `null`.
#[derive(Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct SessionClientInfo {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub platform: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub os: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub browser: Option<String>,
    /// Decided by the server; a missing value reads as [`SessionDevice::Desktop`].
    #[serde(default, deserialize_with = "null_to_default")]
    pub device: SessionDevice,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub location: Option<SessionLocation>,
}

impl fmt::Debug for SessionClientInfo {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str("SessionClientInfo")
    }
}

/// [`SessionClientInfo::device`]: `mobile` or `desktop`; another value is kept.
#[derive(Clone, PartialEq, Eq, Hash, Default)]
pub enum SessionDevice {
    Mobile,
    #[default]
    Desktop,
    Unknown(String),
}

impl SessionDevice {
    /// The wire value.
    #[must_use]
    pub fn as_str(&self) -> &str {
        match self {
            Self::Mobile => "mobile",
            Self::Desktop => "desktop",
            Self::Unknown(value) => value,
        }
    }
}

impl fmt::Debug for SessionDevice {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str("SessionDevice")
    }
}

impl Serialize for SessionDevice {
    fn serialize<S: Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
        serializer.serialize_str(self.as_str())
    }
}

impl<'de> Deserialize<'de> for SessionDevice {
    fn deserialize<D: Deserializer<'de>>(deserializer: D) -> Result<Self, D::Error> {
        let value = String::deserialize(deserializer)?;
        Ok(match value.as_str() {
            "mobile" => Self::Mobile,
            "desktop" => Self::Desktop,
            _ => Self::Unknown(value),
        })
    }
}

/// [`SessionClientInfo::location`]: what the client reported. Each member may be absent or
/// `null`.
#[derive(Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct SessionLocation {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub city: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub region: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub country: Option<String>,
}

impl fmt::Debug for SessionLocation {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str("SessionLocation")
    }
}

/// Body of `POST /auth/sessions/logout` (`LogoutAuthSessionsWithVerificationRequest`): at most
/// [`LOGOUT_SESSIONS_MAX`] hashes. There is no "every other session" route; the client names
/// every hash that is not the current one. Answered by 204.
#[derive(Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct LogoutSessionsRequest {
    pub session_id_hashes: Vec<String>,
    #[serde(flatten)]
    pub sudo: SudoVerification,
}

impl fmt::Debug for LogoutSessionsRequest {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str("LogoutSessionsRequest")
    }
}
