//! Invites (`fork:packages/schema/src/domains/invite/InviteSchemas.ts:11-91`), as the server
//! writes them (`fork:fluxer_api/src/api/invite/InviteModel.ts:43-174`): `GET /invites/{code}`,
//! `POST /invites/{code}` (accept), `POST /channels/{id}/invites` and
//! `GET /channels/{id}/invites`.
//!
//! The schema is a union of a guild and a group DM invite told apart by `type`; both are read
//! into one [`InviteResponse`] whose guild-only members are optional. Everything but `code`,
//! `type` and `channel` is lenient, so an invite for a guild the client cannot read still
//! shows a card.

use serde::{Deserialize, Deserializer, Serialize, Serializer};

use super::{UserPartial, is_false, null_to_default};
use crate::lenient::{lenient_option, lenient_vec};
use crate::{ChannelType, Snowflake, Timestamp};

/// An invite (`GuildInviteResponse | GroupDmInviteResponse`).
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct InviteResponse {
    /// The code at the end of the link.
    pub code: String,
    #[serde(rename = "type")]
    pub r#type: InviteType,
    /// The guild of a guild invite. An unreadable one reads as `None`.
    #[serde(
        default,
        deserialize_with = "lenient_option",
        skip_serializing_if = "Option::is_none"
    )]
    pub guild: Option<InviteGuild>,
    /// The channel the invite lands in, or the group DM.
    pub channel: InviteChannel,
    /// Who made it; `None` when unknown or unreadable.
    #[serde(
        default,
        deserialize_with = "lenient_option",
        skip_serializing_if = "Option::is_none"
    )]
    pub inviter: Option<UserPartial>,
    /// Members of the guild (approximate) or of the group DM.
    #[serde(default, deserialize_with = "null_to_default")]
    pub member_count: u32,
    /// Members online; guild invites only.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub presence_count: Option<u32>,
    /// When it expires; always sent, `null` for an invite that never does.
    #[serde(default, deserialize_with = "lenient_option")]
    pub expires_at: Option<Timestamp>,
    /// Members who joined through it are removed when they go offline without a role.
    #[serde(default, deserialize_with = "null_to_default")]
    pub temporary: bool,
}

/// `type` of an [`InviteResponse`] (`InviteTypes`, `fork:packages/constants/src/
/// ChannelConstants.ts:53-56`).
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum InviteType {
    Guild,
    GroupDm,
    /// A value this client does not know; the raw number is kept.
    Unknown(u8),
}

impl From<u8> for InviteType {
    fn from(value: u8) -> Self {
        match value {
            0 => Self::Guild,
            1 => Self::GroupDm,
            other => Self::Unknown(other),
        }
    }
}

impl From<InviteType> for u8 {
    fn from(value: InviteType) -> Self {
        match value {
            InviteType::Guild => 0,
            InviteType::GroupDm => 1,
            InviteType::Unknown(other) => other,
        }
    }
}

impl Serialize for InviteType {
    fn serialize<S: Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
        serializer.serialize_u8(u8::from(*self))
    }
}

impl<'de> Deserialize<'de> for InviteType {
    fn deserialize<D: Deserializer<'de>>(deserializer: D) -> Result<Self, D::Error> {
        u8::deserialize(deserializer).map(Self::from)
    }
}

/// `guild` of an invite (`GuildPartialResponse`, `mapGuildToPartialResponse`). Banner and
/// splash sizes, the card alignment and badges are not modelled.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct InviteGuild {
    pub id: Snowflake,
    pub name: String,
    /// Icon hash; always sent, `null` without one.
    #[serde(default)]
    pub icon: Option<String>,
    /// Splash hash for the invite accept modal; always sent, `null` without one.
    #[serde(default)]
    pub splash: Option<String>,
    /// Embed splash hash, the picture across the top of the invite card (#632); `null`
    /// without one.
    #[serde(default, deserialize_with = "lenient_option")]
    pub embed_splash: Option<String>,
    /// The embed splash's size in pixels, for the card's aspect ratio; `null` without one.
    #[serde(default, deserialize_with = "lenient_option")]
    pub embed_splash_width: Option<u32>,
    #[serde(default, deserialize_with = "lenient_option")]
    pub embed_splash_height: Option<u32>,
    #[serde(default, deserialize_with = "null_to_default")]
    pub features: Vec<String>,
    /// Opening the invite starts a visit instead of a join. Only sent to callers in the guild
    /// visits experiment; the native client joins either way (spec §17 Q11).
    #[serde(
        default,
        deserialize_with = "null_to_default",
        skip_serializing_if = "is_false"
    )]
    pub visits_enabled: bool,
}

/// `channel` of an invite (`ChannelPartialResponse`, `mapChannelToPartialResponse`).
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct InviteChannel {
    pub id: Snowflake,
    /// Always sent; `null` for an unnamed group DM.
    #[serde(default)]
    pub name: Option<String>,
    #[serde(rename = "type")]
    pub r#type: ChannelType,
    /// Icon hash. The server's partial channel does not carry one today; kept for a group DM
    /// icon when it does.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub icon: Option<String>,
    /// The members of a group DM, by username. Entries that do not parse are dropped.
    #[serde(
        default,
        deserialize_with = "lenient_vec",
        skip_serializing_if = "Vec::is_empty"
    )]
    pub recipients: Vec<InviteRecipient>,
}

/// An element of [`InviteChannel::recipients`].
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct InviteRecipient {
    pub username: String,
}

/// An invite with its metadata (`GuildInviteMetadataResponse | GroupDmInviteMetadataResponse`):
/// the answer of `POST /channels/{id}/invites` and the entries of `GET /channels/{id}/invites`.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct InviteMetadata {
    #[serde(flatten)]
    pub invite: InviteResponse,
    pub created_at: Timestamp,
    #[serde(default, deserialize_with = "null_to_default")]
    pub uses: u32,
    /// 0: no limit.
    #[serde(default, deserialize_with = "null_to_default")]
    pub max_uses: u32,
    /// Seconds, 0 for never; guild invites only.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub max_age: Option<u32>,
}

/// Body of `POST /channels/{id}/invites` (`ChannelInviteCreateRequest`). The default is what
/// the invite modal creates when it opens: 7 days, no use limit, not temporary
/// (`InviteModal.tsx`); `unique` travels only when true.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct ChannelInviteCreate {
    /// Seconds before it expires, 0–604800; 0 never expires.
    pub max_age: u32,
    /// 0–100; 0 is unlimited.
    pub max_uses: u32,
    pub temporary: bool,
    /// Make a new invite instead of reusing a matching one.
    #[serde(
        default,
        deserialize_with = "null_to_default",
        skip_serializing_if = "is_false"
    )]
    pub unique: bool,
}

impl ChannelInviteCreate {
    /// The longest `max_age` the server takes (`MAX_INVITE_AGE_SECONDS`): 7 days.
    pub const MAX_AGE_SECONDS: u32 = 604_800;
    /// The highest `max_uses` the server takes (`MAX_INVITE_USES`).
    pub const MAX_USES: u32 = 100;
}

impl Default for ChannelInviteCreate {
    fn default() -> Self {
        Self {
            max_age: Self::MAX_AGE_SECONDS,
            max_uses: 0,
            temporary: false,
            unique: false,
        }
    }
}
