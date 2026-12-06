//! User profiles: the answer to `GET /users/{id}/profile`
//! (`fork:packages/schema/src/domains/user/UserResponseSchemas.ts`, `UserProfileFullResponse`),
//! as the server builds it (`fork:fluxer_api/src/api/user/services/UserAccountRequestService.ts`,
//! `getUserProfile`, with `mapUserToProfileResponse` and `mapGuildMemberToProfileResponse` of
//! `UserMappers.ts`).
//!
//! The server leaves out what is `undefined` on its side: `guild_member` and
//! `guild_member_profile` without a `guild_id` (or when the user is not a member),
//! `premium_*` without premium, `hidden_profile_badge_count` on someone else's profile,
//! `mutual_friends` and `mutual_guilds` unless asked for, `connected_accounts` for a hidden
//! profile and `profile_limited` unless it is `true`. `operator_pass_since` and
//! `timezone_offset` are always there, possibly `null`.
//!
//! Everything the popout does not need to read the rest is lenient: a badge, a mutual
//! friend or guild, the member or the member profile that does not parse is dropped (with a
//! warning) and the profile still shows.

use serde::{Deserialize, Serialize};

use super::{GuildMember, UserPartial, is_false, null_to_default};
use crate::Snowflake;
use crate::lenient::{lenient_option, lenient_vec};

/// `UserProfileFullResponse`.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct UserProfileResponse {
    /// The user, as everywhere else (`mapUserToPartialResponse`).
    pub user: UserPartial,
    /// The account-wide profile. A profile the viewer may not see has every field `null`;
    /// an unreadable one reads as that too.
    #[serde(default, deserialize_with = "lenient_default")]
    pub user_profile: UserProfile,
    /// The member, when the profile was asked for with a `guild_id` of a guild the user is
    /// in.
    #[serde(
        default,
        deserialize_with = "lenient_option",
        skip_serializing_if = "Option::is_none"
    )]
    pub guild_member: Option<GuildMember>,
    /// The per-guild profile of that member; its non-`null` fields override
    /// [`UserProfileResponse::user_profile`] in that guild.
    #[serde(
        default,
        deserialize_with = "lenient_option",
        skip_serializing_if = "Option::is_none"
    )]
    pub guild_member_profile: Option<GuildMemberProfile>,
    /// Deprecated for badges (`profile_badges` replaces it); kept as sent.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub premium_type: Option<i64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub premium_since: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub premium_lifetime_sequence: Option<i64>,
    /// The badges in display order. Older servers leave it out; this one always sends it.
    #[serde(default, deserialize_with = "lenient_vec")]
    pub profile_badges: Vec<ProfileBadge>,
    /// Always sent; `null` when the user has none or hides it.
    #[serde(default)]
    pub operator_pass_since: Option<String>,
    /// Only on one's own profile.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub hidden_profile_badge_count: Option<i64>,
    /// Only with `with_mutual_friends=true`.
    #[serde(
        default,
        deserialize_with = "lenient_some_vec",
        skip_serializing_if = "Option::is_none"
    )]
    pub mutual_friends: Option<Vec<UserPartial>>,
    /// Only with `with_mutual_guilds=true`.
    #[serde(
        default,
        deserialize_with = "lenient_some_vec",
        skip_serializing_if = "Option::is_none"
    )]
    pub mutual_guilds: Option<Vec<MutualGuild>>,
    /// Verified external accounts (`ConnectionResponse`), in the user's order. Absent for a
    /// hidden profile; an entry that does not parse is dropped.
    #[serde(
        default,
        deserialize_with = "lenient_some_vec",
        skip_serializing_if = "Option::is_none"
    )]
    pub connected_accounts: Option<Vec<ConnectedAccount>>,
    /// Minutes from UTC of the user's local time, or `null` when hidden or unset. Always
    /// sent.
    #[serde(default)]
    pub timezone_offset: Option<i32>,
    /// The user restricted their profile and the viewer does not meet the tier: bio and
    /// pronouns were stripped.
    #[serde(
        default,
        deserialize_with = "null_to_default",
        skip_serializing_if = "is_false"
    )]
    pub profile_limited: bool,
}

/// `user_profile`: the account-wide profile fields. All four are always sent, `banner_color`
/// too (`mapUserToProfileResponse`).
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct UserProfile {
    #[serde(default)]
    pub bio: Option<String>,
    #[serde(default)]
    pub pronouns: Option<String>,
    /// Banner hash (`a_` for an animated one), on `banners/{user}/{hash}`.
    #[serde(default)]
    pub banner: Option<String>,
    /// The colour the banner area has without a banner (`0xRRGGBB`).
    #[serde(default)]
    pub banner_color: Option<u32>,
    /// The colour the user picked (`0xRRGGBB`).
    #[serde(default)]
    pub accent_color: Option<u32>,
}

/// `guild_member_profile`: the member's per-guild overrides. It has no `banner_color`
/// (`mapGuildMemberToProfileResponse`).
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct GuildMemberProfile {
    #[serde(default)]
    pub bio: Option<String>,
    #[serde(default)]
    pub pronouns: Option<String>,
    /// Banner hash, on `guilds/{guild}/users/{user}/banners/{hash}`.
    #[serde(default)]
    pub banner: Option<String>,
    #[serde(default)]
    pub accent_color: Option<u32>,
}

/// An element of `profile_badges` (`ProfileBadgeResponse`). Unknown kinds are kept: the
/// client draws a badge from its other fields.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct ProfileBadge {
    pub key: String,
    pub kind: String,
    /// The tooltip, localised for the viewer.
    pub label: String,
    /// Image hash on `{static_cdn}/badges/{asset}.webp`.
    #[serde(default)]
    pub asset: Option<String>,
    #[serde(default)]
    pub asset_url: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub small_asset: Option<String>,
    #[serde(default)]
    pub aspect_ratio: Option<f64>,
    #[serde(default)]
    pub caption: Option<String>,
    #[serde(default)]
    pub href: Option<String>,
}

/// `POST /users/@me/profile-badges/preview` (`ProfileBadgePreviewRequest`, #1095): the
/// badge settings to preview, as the profile form holds them.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct ProfileBadgePreviewRequest {
    pub hidden_profile_badges: Vec<String>,
    pub premium_badge_masked: bool,
    pub premium_badge_timestamp_hidden: bool,
    pub operator_pass_badge_timestamp_hidden: bool,
    pub operator_pass_badge_count_hidden: bool,
}

/// Its answer (`ProfileBadgePreviewResponse`): every badge the user holds, in display order,
/// with whether these settings hide it, and what other people would see. A badge that does
/// not parse is dropped.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
pub struct ProfileBadgePreview {
    #[serde(default, deserialize_with = "lenient_vec")]
    pub profile_badges: Vec<ProfileBadge>,
    #[serde(default, deserialize_with = "lenient_vec")]
    pub own_badges: Vec<OwnProfileBadge>,
}

/// An element of `own_badges` (`OwnProfileBadgeResponse`): a profile badge and whether the
/// settings previewed hide it.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct OwnProfileBadge {
    #[serde(flatten)]
    pub badge: ProfileBadge,
    #[serde(default, deserialize_with = "null_to_default")]
    pub hidden: bool,
}

/// An element of `connected_accounts` (`ConnectionResponse`,
/// `fork:packages/schema/src/domains/connection/ConnectionSchemas.ts:27-39`).
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct ConnectedAccount {
    pub id: String,
    /// `bsky` or `domain` today (`ConnectionConstants.ts:5-8`); others are kept as sent.
    #[serde(rename = "type")]
    pub r#type: String,
    /// The handle or domain.
    pub name: String,
    pub verified: bool,
    /// `ConnectionVisibilityFlags`: 1 everyone, 2 friends, 4 mutual guilds.
    pub visibility_flags: u32,
    pub sort_order: i32,
}

/// The current user's private note on someone: the answer of `GET /users/@me/notes/{id}`
/// (`UserNoteResponse`) and the body of `PUT /users/@me/notes/{id}` (`UserNoteUpdateRequest`),
/// where `null` or an empty note clears it (`UserAccountNotesService.ts:29-38`). Notes are not
/// part of the profile answer.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct UserNote {
    #[serde(default)]
    pub note: Option<String>,
}

/// `GET /users/@me/notes` (`UserNotesRecordResponse`): every note, by user id.
pub type UserNotes = std::collections::BTreeMap<Snowflake, String>;

/// An element of `mutual_guilds`.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct MutualGuild {
    pub id: Snowflake,
    #[serde(default)]
    pub nick: Option<String>,
}

/// The query of `GET /users/{id}/profile`. The two `with_*` flags travel as the strings
/// `"true"`/`"false"` and are left out when false.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize)]
pub struct UserProfileQuery {
    #[serde(skip_serializing_if = "Option::is_none")]
    pub guild_id: Option<Snowflake>,
    #[serde(skip_serializing_if = "is_false")]
    pub with_mutual_friends: bool,
    #[serde(skip_serializing_if = "is_false")]
    pub with_mutual_guilds: bool,
}

/// Reads an object that may be absent, `null` or unreadable as the type's default.
fn lenient_default<'de, D, T>(deserializer: D) -> Result<T, D::Error>
where
    D: serde::Deserializer<'de>,
    T: serde::de::DeserializeOwned + Default,
{
    Ok(lenient_option(deserializer)?.unwrap_or_default())
}

/// A list that may be absent (`None`), with its unreadable entries dropped.
fn lenient_some_vec<'de, D, T>(deserializer: D) -> Result<Option<Vec<T>>, D::Error>
where
    D: serde::Deserializer<'de>,
    T: serde::de::DeserializeOwned,
{
    lenient_vec(deserializer).map(Some)
}
