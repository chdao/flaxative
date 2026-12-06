//! Presences (`PresenceRecord` in `fork:fluxer_app/src/features/gateway/types/GatewayPresenceTypes.ts`).

use serde::{Deserialize, Deserializer, Serialize};
use serde_json::Value;

use super::activity::{Activity, activities};
use super::{UserRef, is_false, null_to_default};
use crate::{Snowflake, Timestamp, UserStatus};

/// A user's presence, global or within one guild.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Presence {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub guild_id: Option<Snowflake>,
    /// Normally the full user; `{"id"}` only in the offline `PRESENCE_UPDATE` the server sends
    /// when it drops a friend or group-DM subscription (`presence_broadcast_subscriptions.erl`).
    pub user: UserRef,
    /// A missing or `null` status reads as [`UserStatus::Offline`], as in the app.
    #[serde(default = "offline", deserialize_with = "status_or_offline")]
    pub status: UserStatus,
    #[serde(
        default,
        deserialize_with = "null_to_default",
        skip_serializing_if = "is_false"
    )]
    pub afk: bool,
    #[serde(
        default,
        deserialize_with = "null_to_default",
        skip_serializing_if = "is_false"
    )]
    pub mobile: bool,
    /// `None` when absent, `null` or unreadable ([`CustomStatus::from_json`]).
    #[serde(
        default,
        deserialize_with = "custom_status",
        skip_serializing_if = "Option::is_none"
    )]
    pub custom_status: Option<CustomStatus>,
    /// What the user is playing: at most one entry. Missing, `null` and unreadable read as
    /// none, and an entry this client cannot read is skipped
    /// ([`activities_from_json`](super::activities_from_json)); a bad `activities` never
    /// fails the presence. Left off when empty.
    #[serde(
        default,
        deserialize_with = "activities",
        skip_serializing_if = "Vec::is_empty"
    )]
    pub activities: Vec<Activity>,
}

fn offline() -> UserStatus {
    UserStatus::Offline
}

fn status_or_offline<'de, D: Deserializer<'de>>(deserializer: D) -> Result<UserStatus, D::Error> {
    Ok(Option::<UserStatus>::deserialize(deserializer)?.unwrap_or_else(offline))
}

/// Maximum length of a custom status text, in characters (`CustomStatus.ts:28`).
pub const CUSTOM_STATUS_TEXT_LIMIT: usize = 128;

/// A custom status: `CustomStatusResponse` (`fork:packages/schema/src/domains/user/
/// UserResponseSchemas.ts:330-336`) in user settings and presences, the `custom_status` of
/// op 3, and the `CustomStatusPayload` of a settings `PATCH` (`UserRequestSchemas.ts:242-269`).
///
/// Unset members are left off the wire (the server reads absent and `null` alike), and
/// `emoji_animated` only when `true`; the server ignores `emoji_name` when `emoji_id` is set.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct CustomStatus {
    /// At most [`CUSTOM_STATUS_TEXT_LIMIT`] characters.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub text: Option<String>,
    /// When it disappears; the gateway clears it then, and the client hides it.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub expires_at: Option<Timestamp>,
    /// A custom emoji.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub emoji_id: Option<Snowflake>,
    /// A Unicode emoji, or the name of the custom one.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub emoji_name: Option<String>,
    /// The custom emoji is animated (server answers only).
    #[serde(
        default,
        deserialize_with = "null_to_default",
        skip_serializing_if = "is_false"
    )]
    pub emoji_animated: bool,
}

impl CustomStatus {
    /// Reads a custom status the way the original normalises one
    /// (`fork:fluxer_app/src/features/user/state/CustomStatus.ts:55-73`): text and emoji are
    /// trimmed, empty ones are unset, the text is cut to [`CUSTOM_STATUS_TEXT_LIMIT`]
    /// characters, and a status with neither text nor emoji is `None`. A member of the wrong
    /// type is unset; anything that is not an object is `None`. Never fails, never panics.
    /// Expiry is not checked here (it depends on the clock).
    #[must_use]
    pub fn from_json(value: &Value) -> Option<Self> {
        let object = value.as_object()?;
        let string = |key: &str| {
            object
                .get(key)
                .and_then(Value::as_str)
                .map(str::trim)
                .filter(|text| !text.is_empty())
        };
        let text = string("text").map(|text| text.chars().take(CUSTOM_STATUS_TEXT_LIMIT).collect());
        let emoji_id: Option<Snowflake> = string("emoji_id").and_then(|id| id.parse().ok());
        let emoji_name = string("emoji_name").map(str::to_owned);
        if text.is_none() && emoji_id.is_none() && emoji_name.is_none() {
            return None;
        }
        Some(Self {
            text,
            expires_at: string("expires_at").and_then(|at| at.parse().ok()),
            emoji_id,
            emoji_name,
            emoji_animated: object
                .get("emoji_animated")
                .and_then(Value::as_bool)
                .unwrap_or(false),
        })
    }
}

/// `deserialize_with` for a `custom_status` member: [`CustomStatus::from_json`].
pub(crate) fn custom_status<'de, D: Deserializer<'de>>(
    deserializer: D,
) -> Result<Option<CustomStatus>, D::Error> {
    Ok(CustomStatus::from_json(&Value::deserialize(deserializer)?))
}
