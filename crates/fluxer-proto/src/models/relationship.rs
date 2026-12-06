//! Friends, blocks and friend requests (`RelationshipResponse`,
//! `fork:packages/schema/src/domains/user/UserResponseSchemas.ts:492-505`, written by
//! `fork:fluxer_api/src/api/user/UserMappers.ts:375-394`).

use serde::{Deserialize, Deserializer, Serialize, Serializer};

use super::{UserPartial, null_to_default};
use crate::lenient::lenient_option;
use crate::{Snowflake, Timestamp};

/// One relationship: from `GET /users/@me/relationships`, `RELATIONSHIP_ADD|UPDATE`, or
/// `READY.relationships`.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Relationship {
    /// The other user's id.
    pub id: Snowflake,
    #[serde(rename = "type")]
    pub r#type: RelationshipType,
    /// The other user. `None` in `READY`, which strips it (the user is in `READY.users`); a
    /// user that does not parse reads as `None` too.
    #[serde(
        default,
        deserialize_with = "lenient_option",
        skip_serializing_if = "Option::is_none"
    )]
    pub user: Option<UserPartial>,
    /// The nickname the current user gave them; always sent, `null` when unset.
    #[serde(default)]
    pub nickname: Option<String>,
    /// When the relationship started.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub since: Option<Timestamp>,
    /// The current user shares their voice activity with this friend (Active Now). Always
    /// sent over REST; `false` when left out.
    #[serde(default, deserialize_with = "null_to_default")]
    pub share_voice_activity: bool,
    /// This friend shares their voice activity with the current user; the server says `true`
    /// for every type but a friend. `false` when left out.
    #[serde(default, deserialize_with = "null_to_default")]
    pub friend_shares_voice_activity: bool,
}

/// Body of `POST /users/@me/relationships`: a friend request by tag (`FriendRequestByTagRequest`).
/// The original always sends a discriminator, `"0000"` when the user typed none
/// (`AddFriendForm.tsx:66-71`, `RelationshipCommands.ts:33`).
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct FriendRequestByTag {
    pub username: String,
    pub discriminator: String,
}

/// Body of `PUT /users/@me/relationships/{id}` (`RelationshipTypePutRequest`): no type accepts
/// a friend request, [`RelationshipType::Blocked`] blocks.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct RelationshipPut {
    #[serde(rename = "type", default, skip_serializing_if = "Option::is_none")]
    pub r#type: Option<RelationshipType>,
}

impl RelationshipPut {
    /// `{type: 2}`.
    #[must_use]
    pub fn block() -> Self {
        Self {
            r#type: Some(RelationshipType::Blocked),
        }
    }
}

/// Body of `PATCH /users/@me/relationships/{id}` (`RelationshipNicknameUpdateRequest`): the
/// friend's nickname, `null` to clear it. Always sent.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct RelationshipNickname {
    #[serde(default)]
    pub nickname: Option<String>,
}

/// `type` of a [`Relationship`] (`RelationshipTypes`, `fork:packages/constants/src/
/// UserConstants.ts:382-387`).
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum RelationshipType {
    Friend,
    Blocked,
    IncomingRequest,
    OutgoingRequest,
    /// A value this client does not know; the raw number is kept.
    Unknown(u8),
}

impl From<u8> for RelationshipType {
    fn from(value: u8) -> Self {
        match value {
            1 => Self::Friend,
            2 => Self::Blocked,
            3 => Self::IncomingRequest,
            4 => Self::OutgoingRequest,
            other => Self::Unknown(other),
        }
    }
}

impl From<RelationshipType> for u8 {
    fn from(value: RelationshipType) -> Self {
        match value {
            RelationshipType::Friend => 1,
            RelationshipType::Blocked => 2,
            RelationshipType::IncomingRequest => 3,
            RelationshipType::OutgoingRequest => 4,
            RelationshipType::Unknown(other) => other,
        }
    }
}

impl Serialize for RelationshipType {
    fn serialize<S: Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
        serializer.serialize_u8(u8::from(*self))
    }
}

impl<'de> Deserialize<'de> for RelationshipType {
    fn deserialize<D: Deserializer<'de>>(deserializer: D) -> Result<Self, D::Error> {
        u8::deserialize(deserializer).map(Self::from)
    }
}
