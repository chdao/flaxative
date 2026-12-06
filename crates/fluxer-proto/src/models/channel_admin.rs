//! Guild channel administration (Server administration spec §3.6–3.8, §5): the settings
//! screen's `PATCH /channels/{id}`, the one-element `PATCH /guilds/{id}/channels` a drag sends,
//! the announcement follower count, and the override type.
//!
//! Shapes from `fork:packages/schema/src/domains/channel/ChannelRequestSchemas.ts`
//! (`ChannelUpdateRequestBody`, `ChannelPositionUpdateRequest`) and `ChannelFollowSchemas.ts`.

use serde::{Deserialize, Deserializer, Serialize, Serializer};

use super::PermissionOverwrite;
use crate::lenient::lenient_default;
use crate::{ChannelType, Permissions, Snowflake};

/// `PATCH /channels/{id}` for a guild channel or category (`ChannelUpdateRequestBody`,
/// `ChannelRequestSchemas.ts:63-152`, `:395-407`), as the original's channel settings send it
/// (`ChannelCommands.update`, `updatePermissionOverwrites`). Only the set fields travel; the
/// server fills in the channel's `type` when it is absent. The group-DM body stays
/// [`EditChannelRequest`](super::EditChannelRequest).
///
/// The server answers with the [`Channel`](super::Channel) and announces it with
/// `CHANNEL_UPDATE`.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct ChannelUpdateRequest {
    /// 1–100 characters; the server normalises a text channel's name unless the guild has
    /// `TEXT_CHANNEL_FLEXIBLE_NAMES`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub name: Option<String>,
    /// `None`: unchanged. `Some(None)`: cleared (`null`; the server rejects `""`).
    /// `Some(Some(_))`: 1–1024 characters.
    #[serde(
        default,
        deserialize_with = "super::present",
        skip_serializing_if = "Option::is_none"
    )]
    pub topic: Option<Option<String>>,
    /// Slowmode in seconds, 0–21600.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub rate_limit_per_user: Option<u32>,
    /// The announcement switch: only text (0) ↔ announcement (5) is accepted.
    #[serde(rename = "type", default, skip_serializing_if = "Option::is_none")]
    pub r#type: Option<ChannelType>,
    /// A link channel's URL, at most 1024 characters.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub url: Option<String>,
    /// A voice channel's bitrate in bits per second (8000 to the guild's maximum).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub bitrate: Option<u32>,
    /// A voice channel's user limit, 0–99; 0 is no limit.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub user_limit: Option<u16>,
    /// A voice channel's active connections per user, 1–100.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub voice_connection_limit: Option<u16>,
    /// `None`: unchanged. `Some(None)`: "Automatic" (`null`). `Some(Some(id))`: a region of
    /// `GET /channels/{id}/rtc-regions`.
    #[serde(
        default,
        deserialize_with = "super::present",
        skip_serializing_if = "Option::is_none"
    )]
    pub rtc_region: Option<Option<String>>,
    /// The whole override list (`ChannelCommands.updatePermissionOverwrites`); the server
    /// replaces the channel's list with it. `Some(vec![])` removes every override.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub permission_overwrites: Option<Vec<PermissionOverwrite>>,
}

/// One element of `PATCH /guilds/{id}/channels` (`ChannelPositionUpdateRequest`,
/// `ChannelRequestSchemas.ts:464-476`). The server answers 204 and announces the result with
/// `CHANNEL_UPDATE_BULK`.
///
/// `parent_id` and `preceding_sibling_id`: `None` leaves the key out, `Some(None)` writes
/// `null` (no category / first among its siblings).
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct ChannelPosition {
    /// The channel moved.
    pub id: Snowflake,
    /// Its category afterwards.
    #[serde(
        default,
        deserialize_with = "super::present",
        skip_serializing_if = "Option::is_none"
    )]
    pub parent_id: Option<Option<Snowflake>>,
    /// The sibling directly above it afterwards.
    #[serde(
        default,
        deserialize_with = "super::present",
        skip_serializing_if = "Option::is_none"
    )]
    pub preceding_sibling_id: Option<Option<Snowflake>>,
    /// Sync its overrides with the new category.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub lock_permissions: Option<bool>,
    /// Its position afterwards (non-negative).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub position: Option<i32>,
}

impl ChannelPosition {
    /// The element a drag sends (`GuildCommands.ts:87-97`, `channelMovePayload`): every key,
    /// ids `null` when absent, and `lock_permissions` always `false` (a channel moved into a
    /// category keeps its overrides). The request is `[this]`, one element.
    #[must_use]
    pub fn moved(
        id: Snowflake,
        parent_id: Option<Snowflake>,
        preceding_sibling_id: Option<Snowflake>,
        position: i32,
    ) -> Self {
        Self {
            id,
            parent_id: Some(parent_id),
            preceding_sibling_id: Some(preceding_sibling_id),
            lock_permissions: Some(false),
            position: Some(position),
        }
    }
}

/// Answer of `GET /channels/{id}/follower-stats` (`ChannelFollowerStatsResponse`,
/// `S/channel/ChannelFollowSchemas.ts:19-22`): who follows an announcement channel. A count
/// that does not parse reads as 0.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct FollowerStats {
    /// Channels following it.
    #[serde(default, deserialize_with = "lenient_default")]
    pub channel_count: u32,
    /// Distinct guilds following it.
    #[serde(default, deserialize_with = "lenient_default")]
    pub guild_count: u32,
}

impl FollowerStats {
    /// Some channel follows it: turning the announcement switch off asks first
    /// (`ChannelOverviewTab.tsx`, `followerCount !== 0`).
    #[must_use]
    pub fn has_followers(&self) -> bool {
        self.channel_count != 0
    }
}

/// What a [`PermissionOverwrite`] applies to (`ChannelOverwriteType`, `"type"` on the wire:
/// 0 = role, 1 = member). A value this client does not know is kept.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum OverwriteType {
    /// A role; the override's id is the role's (the guild's id for @everyone).
    Role,
    /// A member; the override's id is the user's.
    Member,
    /// A value this client does not know; the raw number is kept.
    Unknown(u8),
}

impl From<u8> for OverwriteType {
    fn from(value: u8) -> Self {
        match value {
            0 => Self::Role,
            1 => Self::Member,
            other => Self::Unknown(other),
        }
    }
}

impl From<OverwriteType> for u8 {
    fn from(value: OverwriteType) -> Self {
        match value {
            OverwriteType::Role => 0,
            OverwriteType::Member => 1,
            OverwriteType::Unknown(other) => other,
        }
    }
}

impl Serialize for OverwriteType {
    fn serialize<S: Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
        serializer.serialize_u8(u8::from(*self))
    }
}

impl<'de> Deserialize<'de> for OverwriteType {
    fn deserialize<D: Deserializer<'de>>(deserializer: D) -> Result<Self, D::Error> {
        u8::deserialize(deserializer).map(Self::from)
    }
}

impl PermissionOverwrite {
    /// An override for a role (`type` 0); the guild's id is @everyone.
    #[must_use]
    pub fn role(id: Snowflake, allow: Permissions, deny: Permissions) -> Self {
        Self {
            id,
            kind: u8::from(OverwriteType::Role),
            allow,
            deny,
        }
    }

    /// An override for a member (`type` 1).
    #[must_use]
    pub fn member(id: Snowflake, allow: Permissions, deny: Permissions) -> Self {
        Self {
            id,
            kind: u8::from(OverwriteType::Member),
            allow,
            deny,
        }
    }

    /// What it applies to, read from [`Self::kind`].
    #[must_use]
    pub fn overwrite_type(&self) -> OverwriteType {
        OverwriteType::from(self.kind)
    }
}
