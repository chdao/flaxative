//! Member moderation, bans and the members page (Server administration, spec §3.5):
//! `PATCH /guilds/{g}/members/{u}` (and `…/@me`), `PUT /guilds/{g}/bans/{u}`,
//! `GET /guilds/{g}/bans` and `POST /guilds/{g}/members-search`.
//!
//! Shapes from `fork:packages/schema/src/domains/guild/GuildRequestSchemas.ts`
//! (`GuildMemberUpdateRequest`, `GuildBanCreateRequest`), `GuildMemberSchemas.ts`
//! (`GuildBanResponse`) and `GuildMemberSearchSchemas.ts`; bodies as the original builds them
//! (`fork:fluxer_app/src/features/member/commands/GuildMemberCommands.ts`,
//! `features/guild/commands/GuildCommands.ts`,
//! `features/channel/components/guild_members_page/SearchApi.ts`).

use std::fmt;

use serde::de::{self, Visitor};
use serde::{Deserialize, Deserializer, Serialize, Serializer};
use serde_json::Value;

use super::{SortOrder, UserPartial, null_to_default, present};
use crate::lenient::{lenient_default, lenient_option, lenient_vec};
use crate::{Snowflake, Timestamp};

/// The moderation fields of `PATCH /guilds/{g}/members/{u}` (`GuildMemberUpdateRequest`) and
/// `PATCH /guilds/{g}/members/@me` (`MyGuildMemberUpdateRequest`, which has no `roles`). Only
/// the fields that are set travel; the voice fields are [`MemberVoicePatch`]'s.
///
/// [`MemberVoicePatch`]: super::MemberVoicePatch
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct MemberUpdateRequest {
    /// `None`: unchanged; `Some(None)`: `null`, which clears the nickname.
    #[serde(
        default,
        deserialize_with = "present",
        skip_serializing_if = "Option::is_none"
    )]
    pub nick: Option<Option<String>>,
    /// The member's whole role list (never with `@me`).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub roles: Option<Vec<Snowflake>>,
    /// `None`: unchanged; `Some(None)`: `null`, which removes a timeout.
    #[serde(
        default,
        deserialize_with = "present",
        skip_serializing_if = "Option::is_none"
    )]
    pub communication_disabled_until: Option<Option<Timestamp>>,
    /// 1–512 characters; sent only with a timeout that has a reason.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub timeout_reason: Option<String>,
}

impl MemberUpdateRequest {
    /// The longest nickname the server takes.
    pub const NICK_MAX: usize = 32;
    /// The longest timeout reason the server takes.
    pub const TIMEOUT_REASON_MAX: usize = 512;
    /// The longest timeout the server takes (`TIMEOUT_CANNOT_EXCEED_365_DAYS`), in seconds.
    pub const TIMEOUT_MAX_SECONDS: u64 = 365 * 24 * 60 * 60;

    /// `{nick}`: a blank nickname is `null`, which clears it (the server also reads a blank
    /// string as `null`).
    #[must_use]
    pub fn nick(nick: &str) -> Self {
        let nick = nick.trim();
        Self {
            nick: Some((!nick.is_empty()).then(|| nick.to_owned())),
            ..Self::default()
        }
    }

    /// `{roles}`: the member's roles as they should be.
    #[must_use]
    pub fn roles(roles: Vec<Snowflake>) -> Self {
        Self {
            roles: Some(roles),
            ..Self::default()
        }
    }

    /// `{communication_disabled_until, timeout_reason?}` (`timeoutPatch`): the reason travels
    /// only when it is not empty.
    #[must_use]
    pub fn timeout(until: Timestamp, reason: Option<String>) -> Self {
        Self {
            communication_disabled_until: Some(Some(until)),
            timeout_reason: reason.filter(|reason| !reason.is_empty()),
            ..Self::default()
        }
    }

    /// `{communication_disabled_until: null}`: "Remove timeout".
    #[must_use]
    pub fn remove_timeout() -> Self {
        Self {
            communication_disabled_until: Some(None),
            ..Self::default()
        }
    }
}

/// `GuildMemberProfileFlags.AVATAR_UNSET`: the member shows the default avatar, ignoring the
/// global one ("Don't show"; `fork:packages/constants/src/GuildConstants.ts:61-64`).
pub const MEMBER_AVATAR_UNSET: u32 = 1;
/// `GuildMemberProfileFlags.BANNER_UNSET`: the member shows no banner, only the accent colour,
/// ignoring the global one ("Don't show").
pub const MEMBER_BANNER_UNSET: u32 = 2;
/// The longest member bio the server takes (`MyGuildMemberUpdateRequest.bio`, 1–320), in
/// UTF-16 units.
pub const MEMBER_BIO_MAX: usize = 320;
/// The longest member pronouns the server takes (`MyGuildMemberUpdateRequest.pronouns`, 1–40).
pub const MEMBER_PRONOUNS_MAX: usize = 40;

/// The profile members of `PATCH /guilds/{g}/members/@me` (`MyGuildMemberUpdateRequest`,
/// `fork:packages/schema/src/domains/guild/GuildRequestSchemas.ts:132-171`): the community
/// profile's save (Community profiles; spec §6.1). Kept apart from [`MemberUpdateRequest`],
/// which moderation uses and whose `Debug` prints the nickname.
///
/// Every member: `None` is absent (unchanged), `Some(None)` is `null` (cleared). `avatar` and
/// `banner` are `data:` URIs. `Debug` shows the length of every text and picture, never its
/// content.
#[derive(Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct MemberProfilePatch {
    /// 1–[`MemberUpdateRequest::NICK_MAX`]; `null` clears the community nickname.
    #[serde(
        default,
        deserialize_with = "present",
        skip_serializing_if = "Option::is_none"
    )]
    pub nick: Option<Option<String>>,
    /// A `data:` URI; `null` removes the community avatar.
    #[serde(
        default,
        deserialize_with = "present",
        skip_serializing_if = "Option::is_none"
    )]
    pub avatar: Option<Option<String>>,
    /// A `data:` URI; `null` removes the community banner.
    #[serde(
        default,
        deserialize_with = "present",
        skip_serializing_if = "Option::is_none"
    )]
    pub banner: Option<Option<String>>,
    /// 1–[`MEMBER_BIO_MAX`]; `null` clears it.
    #[serde(
        default,
        deserialize_with = "present",
        skip_serializing_if = "Option::is_none"
    )]
    pub bio: Option<Option<String>>,
    /// 1–[`MEMBER_PRONOUNS_MAX`]; `null` clears them.
    #[serde(
        default,
        deserialize_with = "present",
        skip_serializing_if = "Option::is_none"
    )]
    pub pronouns: Option<Option<String>>,
    /// `0xRRGGBB`; `null` goes back to the global one.
    #[serde(
        default,
        deserialize_with = "present",
        skip_serializing_if = "Option::is_none"
    )]
    pub accent_color: Option<Option<u32>>,
    /// [`MEMBER_AVATAR_UNSET`] | [`MEMBER_BANNER_UNSET`]; `null` clears both.
    #[serde(
        default,
        deserialize_with = "present",
        skip_serializing_if = "Option::is_none"
    )]
    pub profile_flags: Option<Option<u32>>,
}

impl MemberProfilePatch {
    /// Nothing would travel: the body would be `{}`.
    #[must_use]
    pub fn is_empty(&self) -> bool {
        *self == Self::default()
    }
}

/// A patch member's text: absent, `null`, or its length in bytes.
struct PatchBytes<'a>(&'a Option<Option<String>>);

impl fmt::Debug for PatchBytes<'_> {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self.0 {
            Some(Some(text)) => write!(f, "Some(<{} bytes>)", text.len()),
            Some(None) => f.write_str("null"),
            None => f.write_str("absent"),
        }
    }
}

/// A patch member's number: absent, `null`, or the value.
struct PatchValue<'a>(&'a Option<Option<u32>>);

impl fmt::Debug for PatchValue<'_> {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self.0 {
            Some(Some(value)) => write!(f, "Some({value})"),
            Some(None) => f.write_str("null"),
            None => f.write_str("absent"),
        }
    }
}

impl fmt::Debug for MemberProfilePatch {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("MemberProfilePatch")
            .field("nick", &PatchBytes(&self.nick))
            .field("avatar", &PatchBytes(&self.avatar))
            .field("banner", &PatchBytes(&self.banner))
            .field("bio", &PatchBytes(&self.bio))
            .field("pronouns", &PatchBytes(&self.pronouns))
            .field("accent_color", &PatchValue(&self.accent_color))
            .field("profile_flags", &PatchValue(&self.profile_flags))
            .finish()
    }
}

/// Body of `PUT /guilds/{g}/bans/{u}` (`GuildBanCreateRequest`), as `banMemberRequest` in the
/// original's `GuildCommands.ts` builds it: all three fields always, `reason` `null` when
/// empty, `ban_duration_seconds` 0 for a permanent ban.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct BanCreateRequest {
    /// Seconds of the user's messages to delete, 0–[`Self::MAX_DELETE_MESSAGE_SECONDS`].
    #[serde(default, deserialize_with = "null_to_default")]
    pub delete_message_seconds: u32,
    /// At most [`Self::REASON_MAX`] characters.
    #[serde(default)]
    pub reason: Option<String>,
    /// 0 (permanent) or [`Self::MIN_TEMP_BAN_SECONDS`]–[`Self::MAX_TEMP_BAN_SECONDS`].
    #[serde(default, deserialize_with = "null_to_default")]
    pub ban_duration_seconds: u64,
}

impl BanCreateRequest {
    /// Seven days.
    pub const MAX_DELETE_MESSAGE_SECONDS: u32 = 604_800;
    /// `MIN_TEMP_BAN_DURATION_SECONDS`.
    pub const MIN_TEMP_BAN_SECONDS: u64 = 60;
    /// `MAX_TEMP_BAN_DURATION_SECONDS`: two years.
    pub const MAX_TEMP_BAN_SECONDS: u64 = 63_072_000;
    /// The longest reason the server takes.
    pub const REASON_MAX: usize = 512;
}

/// One entry of `GET /guilds/{g}/bans` (`GuildBanResponse`). The server always writes
/// `reason` and `expires_at`, `null` when there is none (`GuildModel.ts` `mapBanWithUser`).
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct GuildBan {
    /// The banned user.
    pub user: UserPartial,
    #[serde(default)]
    pub reason: Option<String>,
    /// Who banned them.
    pub moderator_id: Snowflake,
    pub banned_at: Timestamp,
    /// `None`: permanent.
    #[serde(default)]
    pub expires_at: Option<Timestamp>,
}

impl GuildBan {
    /// Reads the answer of `GET /guilds/{g}/bans`, dropping (with a warning) the entries that
    /// do not parse; anything but a list is an empty list.
    #[must_use]
    pub fn list_from_value(value: Value) -> Vec<GuildBan> {
        lenient_vec(value).unwrap_or_default()
    }
}

/// `sort_by` of a member search.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub enum MemberSort {
    /// What the original always sends.
    #[default]
    #[serde(rename = "joinedAt")]
    JoinedAt,
    #[serde(rename = "relevance")]
    Relevance,
}

/// How a member joined (`JoinSourceTypes`, `fork:packages/constants/src/GuildConstants.ts`).
/// A value this client does not know is kept.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum JoinSourceType {
    /// Created the community.
    Creator,
    InstantInvite,
    VanityUrl,
    BotInvite,
    AdminForceAdd,
    Discovery,
    /// A value this client does not know; the raw number is kept.
    Unknown(i32),
}

impl From<i32> for JoinSourceType {
    fn from(value: i32) -> Self {
        match value {
            0 => Self::Creator,
            1 => Self::InstantInvite,
            2 => Self::VanityUrl,
            3 => Self::BotInvite,
            4 => Self::AdminForceAdd,
            6 => Self::Discovery,
            other => Self::Unknown(other),
        }
    }
}

impl From<JoinSourceType> for i32 {
    fn from(value: JoinSourceType) -> Self {
        match value {
            JoinSourceType::Creator => 0,
            JoinSourceType::InstantInvite => 1,
            JoinSourceType::VanityUrl => 2,
            JoinSourceType::BotInvite => 3,
            JoinSourceType::AdminForceAdd => 4,
            JoinSourceType::Discovery => 6,
            JoinSourceType::Unknown(other) => other,
        }
    }
}

impl Serialize for JoinSourceType {
    fn serialize<S: Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
        serializer.serialize_i32(i32::from(*self))
    }
}

impl<'de> Deserialize<'de> for JoinSourceType {
    fn deserialize<D: Deserializer<'de>>(deserializer: D) -> Result<Self, D::Error> {
        i32::deserialize(deserializer).map(Self::from)
    }
}

/// Body of `POST /guilds/{g}/members-search` (`GuildMemberSearchRequest`), as
/// `buildMemberSearchParams` builds it: `limit`, `offset`, `sort_by` and `sort_order` always,
/// each filter only when it is set. The default is the first page of 25, newest first.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct MemberSearchRequest {
    /// "Search by username or ID", at most [`Self::QUERY_MAX`] characters.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub query: Option<String>,
    /// 1–100 (the page sizes are 12, 25, 50 and 100).
    pub limit: u32,
    pub offset: u32,
    /// Members with all of these roles, at most [`Self::ROLE_IDS_MAX`].
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub role_ids: Vec<Snowflake>,
    /// Joined at or after, Unix seconds.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub joined_at_gte: Option<i64>,
    /// Joined at or before, Unix seconds.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub joined_at_lte: Option<i64>,
    /// Account created at or after, Unix seconds ("Joined Fluxer").
    #[serde(skip_serializing_if = "Option::is_none")]
    pub user_created_at_gte: Option<i64>,
    /// Account created at or before, Unix seconds.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub user_created_at_lte: Option<i64>,
    /// Join methods (honoured with `MANAGE_GUILD` only), at most 10.
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub join_source_type: Vec<JoinSourceType>,
    /// Invite codes used to join (honoured with `MANAGE_GUILD` only), at most 10.
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub source_invite_code: Vec<String>,
    pub sort_by: MemberSort,
    pub sort_order: SortOrder,
}

impl MemberSearchRequest {
    /// The longest query the server takes.
    pub const QUERY_MAX: usize = 100;
    /// The most roles a search may filter by.
    pub const ROLE_IDS_MAX: usize = 10;
    /// The page size the members page starts with.
    pub const DEFAULT_LIMIT: u32 = 25;
}

impl Default for MemberSearchRequest {
    fn default() -> Self {
        Self {
            query: None,
            limit: Self::DEFAULT_LIMIT,
            offset: 0,
            role_ids: Vec::new(),
            joined_at_gte: None,
            joined_at_lte: None,
            user_created_at_gte: None,
            user_created_at_lte: None,
            join_source_type: Vec::new(),
            source_invite_code: Vec::new(),
            sort_by: MemberSort::JoinedAt,
            sort_order: SortOrder::Desc,
        }
    }
}

/// The answer of `POST /guilds/{g}/members-search` (`GuildMemberSearchResponse`). While the
/// server indexes the community it answers `indexing: true` with no members; the original
/// asks again every 5 seconds.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct MemberSearchResponse {
    pub guild_id: Snowflake,
    /// This page. A member that does not parse is dropped.
    #[serde(default, deserialize_with = "lenient_vec")]
    pub members: Vec<MemberSearchResult>,
    #[serde(default, deserialize_with = "lenient_default")]
    pub page_result_count: u32,
    /// Matches over every page.
    #[serde(default, deserialize_with = "lenient_default")]
    pub total_result_count: u32,
    #[serde(default, deserialize_with = "null_to_default")]
    pub indexing: bool,
}

/// One member of a search (`GuildMemberSearchResult`): what the members page shows without
/// the member being in the store.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct MemberSearchResult {
    /// `"{guild_id}:{user_id}"`.
    #[serde(default, deserialize_with = "null_to_default")]
    pub id: String,
    pub guild_id: Snowflake,
    pub user_id: Snowflake,
    pub username: String,
    #[serde(default, deserialize_with = "null_to_default")]
    pub discriminator: String,
    #[serde(default)]
    pub global_name: Option<String>,
    /// The community nickname.
    #[serde(default)]
    pub nickname: Option<String>,
    /// An id that does not parse is dropped.
    #[serde(default, deserialize_with = "lenient_vec")]
    pub role_ids: Vec<Snowflake>,
    /// When they joined, Unix seconds (a fraction is dropped).
    #[serde(default, deserialize_with = "unix_seconds")]
    pub joined_at: i64,
    #[serde(default, deserialize_with = "lenient_default")]
    pub supplemental: MemberSearchSupplemental,
    #[serde(default, deserialize_with = "null_to_default")]
    pub is_bot: bool,
}

impl MemberSearchResult {
    /// "Joined Fluxer": the creation time of the user's id.
    #[must_use]
    pub fn user_created_at(&self) -> Timestamp {
        self.user_id.timestamp()
    }
}

/// How a member joined. The server sends all three, `null` without `MANAGE_GUILD`.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct MemberSearchSupplemental {
    /// A value that is not a number reads as `None`.
    #[serde(default, deserialize_with = "lenient_option")]
    pub join_source_type: Option<JoinSourceType>,
    #[serde(default)]
    pub source_invite_code: Option<String>,
    /// Who made the invite they used.
    #[serde(default, deserialize_with = "lenient_option")]
    pub inviter_id: Option<Snowflake>,
}

/// Reads a JSON number of seconds as whole seconds (`z.number()`, so a fraction is possible);
/// `null` is 0.
fn unix_seconds<'de, D: Deserializer<'de>>(deserializer: D) -> Result<i64, D::Error> {
    struct SecondsVisitor;

    impl Visitor<'_> for SecondsVisitor {
        type Value = i64;

        fn expecting(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
            f.write_str("a number of seconds")
        }

        fn visit_i64<E: de::Error>(self, value: i64) -> Result<i64, E> {
            Ok(value)
        }

        fn visit_u64<E: de::Error>(self, value: u64) -> Result<i64, E> {
            i64::try_from(value).map_err(|_| E::custom("seconds out of range"))
        }

        fn visit_f64<E: de::Error>(self, value: f64) -> Result<i64, E> {
            // ±2^53: the exact integers of an `f64`, far beyond any real instant.
            const LIMIT: f64 = 9_007_199_254_740_992.0;
            if value.is_finite() && value.abs() <= LIMIT {
                #[expect(
                    clippy::cast_possible_truncation,
                    reason = "finite and within ±2^53; dropping the fraction is the intent"
                )]
                Ok(value.trunc() as i64)
            } else {
                Err(E::custom("seconds out of range"))
            }
        }

        fn visit_unit<E: de::Error>(self) -> Result<i64, E> {
            Ok(0)
        }

        fn visit_none<E: de::Error>(self) -> Result<i64, E> {
            Ok(0)
        }
    }

    deserializer.deserialize_any(SecondsVisitor)
}
