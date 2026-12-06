//! Per-guild notification settings (`UserGuildSettingsResponse`,
//! `fork:packages/schema/src/domains/user/UserResponseSchemas.ts:447-486`) and the body that
//! changes them (`UserGuildSettingsUpdateRequest`, `UserRequestSchemas.ts:449-497`).
//!
//! One object per guild, plus one with `guild_id: null` for direct messages (a DM's mute is
//! the override of its channel there). They arrive in `READY.user_guild_settings` and in
//! `USER_GUILD_SETTINGS_UPDATE`, and are changed with
//! `PATCH /users/@me/guilds/{guild_id|@me}/settings`: scalars are partial, but
//! `channel_overrides` **replaces the whole map** on the server, so a write carries every
//! override (or `null` to clear them all).
//!
//! Everything is read leniently: a member that does not parse reads as the original client's
//! default (`fork:fluxer_app/src/features/user/state/UserGuildSettings.ts:67-87`), an override
//! that does not parse is dropped, and an unknown notification level is kept as
//! [`MessageNotifications::Unknown`].

use std::collections::BTreeMap;

use serde::de::{self, Deserializer};
use serde::{Deserialize, Serialize, Serializer};
use serde_json::Value;

use crate::lenient::{lenient_default, lenient_option};
use crate::{Snowflake, Timestamp};

/// A notification level (`MessageNotifications`,
/// `fork:packages/constants/src/NotificationConstants.ts`): travels as a small integer.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum MessageNotifications {
    /// `-1`: no value.
    Null,
    /// `0`: every message notifies.
    AllMessages,
    /// `1`: only mentions notify.
    OnlyMentions,
    /// `2`: nothing notifies.
    NoMessages,
    /// `3`: a channel override that follows its category or guild.
    Inherit,
    /// A level this client does not know; the raw number is kept and written back.
    Unknown(i8),
}

impl MessageNotifications {
    /// The wire value.
    #[must_use]
    pub fn to_wire(self) -> i8 {
        match self {
            Self::Null => -1,
            Self::AllMessages => 0,
            Self::OnlyMentions => 1,
            Self::NoMessages => 2,
            Self::Inherit => 3,
            Self::Unknown(other) => other,
        }
    }

    /// The level for a wire value.
    #[must_use]
    pub fn from_wire(value: i8) -> Self {
        match value {
            -1 => Self::Null,
            0 => Self::AllMessages,
            1 => Self::OnlyMentions,
            2 => Self::NoMessages,
            3 => Self::Inherit,
            other => Self::Unknown(other),
        }
    }
}

impl Serialize for MessageNotifications {
    fn serialize<S: Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
        serializer.serialize_i8(self.to_wire())
    }
}

impl<'de> Deserialize<'de> for MessageNotifications {
    fn deserialize<D: Deserializer<'de>>(deserializer: D) -> Result<Self, D::Error> {
        let value = i64::deserialize(deserializer)?;
        i8::try_from(value).map(Self::from_wire).map_err(|_| {
            de::Error::invalid_value(de::Unexpected::Signed(value), &"a notification level")
        })
    }
}

/// How long something is muted (`mute_config`). `None` where it is used means "until unmuted".
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct MuteConfig {
    /// When the mute ends. `None` (also for a value that is not a timestamp, as the original
    /// reads it) is indefinite.
    #[serde(default, deserialize_with = "lenient_option")]
    pub end_time: Option<Timestamp>,
    /// The duration the user picked, in **milliseconds** as the original client sends it
    /// (spec §17 Q10; the response schema says seconds). `0` when missing.
    #[serde(default, deserialize_with = "lenient_default")]
    pub selected_time_window: i64,
}

/// One channel's (or category's) override in [`UserGuildSettings::channel_overrides`].
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct ChannelOverride {
    /// The category is collapsed in the channel list (synced).
    #[serde(default, deserialize_with = "lenient_default")]
    pub collapsed: bool,
    /// [`MessageNotifications::Inherit`] when missing or unreadable.
    #[serde(default = "inherit", deserialize_with = "level_or_inherit")]
    pub message_notifications: MessageNotifications,
    #[serde(default, deserialize_with = "lenient_default")]
    pub muted: bool,
    /// Always written (`null` for none).
    #[serde(default, deserialize_with = "lenient_option")]
    pub mute_config: Option<MuteConfig>,
    /// The unread-badge level (`null` follows the notification level). Not used by this
    /// client; kept so a whole-map write does not clear it.
    #[serde(default, deserialize_with = "lenient_option")]
    pub unread_badges: Option<MessageNotifications>,
    /// Override flags (`NEW_FORUM_THREADS_OFF` 1 << 13, `NEW_FORUM_THREADS_ON` 1 << 14). Not
    /// used by this client; kept so a whole-map write does not clear them.
    #[serde(
        default,
        deserialize_with = "lenient_option",
        skip_serializing_if = "Option::is_none"
    )]
    pub flags: Option<i32>,
}

impl Default for ChannelOverride {
    /// A new override, as the original makes one (`UserGuildSettings.ts:80-87`).
    fn default() -> Self {
        Self {
            collapsed: false,
            message_notifications: MessageNotifications::Inherit,
            muted: false,
            mute_config: None,
            unread_badges: None,
            flags: None,
        }
    }
}

/// The user's notification settings for one guild, or for direct messages (`guild_id`
/// `None`).
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct UserGuildSettings {
    /// `None` for the direct-message scope (`@me`).
    #[serde(default, deserialize_with = "lenient_option")]
    pub guild_id: Option<Snowflake>,
    /// [`MessageNotifications::AllMessages`] when missing or unreadable.
    #[serde(default = "all_messages", deserialize_with = "level_or_all_messages")]
    pub message_notifications: MessageNotifications,
    #[serde(default, deserialize_with = "lenient_default")]
    pub muted: bool,
    /// Always written (`null` for none).
    #[serde(default, deserialize_with = "lenient_option")]
    pub mute_config: Option<MuteConfig>,
    /// `true` when missing.
    #[serde(default = "yes", deserialize_with = "bool_or_true")]
    pub mobile_push: bool,
    #[serde(default, deserialize_with = "lenient_default")]
    pub suppress_everyone: bool,
    #[serde(default, deserialize_with = "lenient_default")]
    pub suppress_roles: bool,
    #[serde(default, deserialize_with = "lenient_default")]
    pub hide_muted_channels: bool,
    /// Per channel or category. The server sends an object keyed by channel id, `null` when
    /// there is none; a list of overrides with `channel_id` is also read (the original
    /// accepts it). Written back as the server writes it (`null` when empty).
    #[serde(
        default,
        deserialize_with = "overrides_by_id",
        serialize_with = "overrides_or_null"
    )]
    pub channel_overrides: BTreeMap<Snowflake, ChannelOverride>,
    /// The guild's unread-badge level (`null` follows the notification level). Not used by
    /// this client.
    #[serde(default, deserialize_with = "lenient_option")]
    pub unread_badges: Option<MessageNotifications>,
    /// Bumped by the server on every write.
    #[serde(
        default,
        deserialize_with = "lenient_option",
        skip_serializing_if = "Option::is_none"
    )]
    pub version: Option<u64>,
}

impl Default for UserGuildSettings {
    /// The original's defaults for a guild the server has no settings for
    /// (`UserGuildSettings.ts:67-79`).
    fn default() -> Self {
        Self {
            guild_id: None,
            message_notifications: MessageNotifications::AllMessages,
            muted: false,
            mute_config: None,
            mobile_push: true,
            suppress_everyone: false,
            suppress_roles: false,
            hide_muted_channels: false,
            channel_overrides: BTreeMap::new(),
            unread_badges: None,
            version: None,
        }
    }
}

/// Body of `PATCH /users/@me/guilds/{guild_id|@me}/settings`: only the fields that are set
/// go out. The answer, and the `USER_GUILD_SETTINGS_UPDATE` that follows, is the full
/// [`UserGuildSettings`].
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct UserGuildSettingsPatch {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub message_notifications: Option<MessageNotifications>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub muted: Option<bool>,
    /// `Some(None)` sends `null` (no expiry configured).
    #[serde(
        default,
        deserialize_with = "super::present",
        skip_serializing_if = "Option::is_none"
    )]
    pub mute_config: Option<Option<MuteConfig>>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub mobile_push: Option<bool>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub suppress_everyone: Option<bool>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub suppress_roles: Option<bool>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub hide_muted_channels: Option<bool>,
    /// The **whole** map: the server replaces what it has with it. `Some(None)` sends `null`
    /// and clears every override.
    #[serde(
        default,
        deserialize_with = "super::present",
        skip_serializing_if = "Option::is_none"
    )]
    pub channel_overrides: Option<Option<BTreeMap<Snowflake, ChannelOverride>>>,
}

fn inherit() -> MessageNotifications {
    MessageNotifications::Inherit
}

fn all_messages() -> MessageNotifications {
    MessageNotifications::AllMessages
}

fn yes() -> bool {
    true
}

fn level_or_inherit<'de, D: Deserializer<'de>>(
    deserializer: D,
) -> Result<MessageNotifications, D::Error> {
    Ok(lenient_option(deserializer)?.unwrap_or_else(inherit))
}

fn level_or_all_messages<'de, D: Deserializer<'de>>(
    deserializer: D,
) -> Result<MessageNotifications, D::Error> {
    Ok(lenient_option(deserializer)?.unwrap_or_else(all_messages))
}

fn bool_or_true<'de, D: Deserializer<'de>>(deserializer: D) -> Result<bool, D::Error> {
    Ok(lenient_option(deserializer)?.unwrap_or(true))
}

/// One override, dropped (with a warning) when it is not an object of the right shape.
fn read_override(value: Value) -> Option<ChannelOverride> {
    if !value.is_object() {
        tracing::warn!("skipping a channel override that is not an object");
        return None;
    }
    serde_json::from_value(value)
        .map_err(|error| tracing::warn!(%error, "skipping a malformed channel override"))
        .ok()
}

fn overrides_by_id<'de, D: Deserializer<'de>>(
    deserializer: D,
) -> Result<BTreeMap<Snowflake, ChannelOverride>, D::Error> {
    let entries: Vec<(Option<Snowflake>, Value)> = match Value::deserialize(deserializer)? {
        Value::Object(map) => map
            .into_iter()
            .map(|(key, value)| (key.parse().ok(), value))
            .collect(),
        Value::Array(items) => items
            .into_iter()
            .map(|item| {
                let id = item
                    .get("channel_id")
                    .cloned()
                    .and_then(|id| serde_json::from_value(id).ok());
                (id, item)
            })
            .collect(),
        _ => Vec::new(),
    };
    Ok(entries
        .into_iter()
        .filter_map(|(id, value)| {
            let Some(id) = id else {
                tracing::warn!("skipping a channel override without a channel id");
                return None;
            };
            Some((id, read_override(value)?))
        })
        .collect())
}

fn overrides_or_null<S: Serializer>(
    overrides: &BTreeMap<Snowflake, ChannelOverride>,
    serializer: S,
) -> Result<S::Ok, S::Error> {
    if overrides.is_empty() {
        serializer.serialize_none()
    } else {
        overrides.serialize(serializer)
    }
}
