//! User settings (`UserSettingsResponse`). Kept as the JSON the server sent, so a member this
//! client does not know survives being stored, compared and sent back; every member the
//! client reads has a typed accessor with the server's default
//! (`api/models/UserSettings.ts:186-257`), and every member it writes is a member of
//! [`UserSettingsPatch`]. The members of the server's schema that have no accessor are
//! [`UserSettings::NOT_READ`]. The synced preferences inside are decoded by [`crate::prefs`].

use serde::{Deserialize, Deserializer, Serialize, Serializer};
use serde_json::Value;

use super::CustomStatus;
use crate::prefs::{PrefsError, SyncedPreferences};
use crate::{
    FriendSourceFlags, GroupDmAddFlags, IncomingCallFlags, ProfilePrivacy, Snowflake, Theme,
    TimeFormat, Timestamp, TimestampFormat, UserStatus,
};

/// Default of `afk_timeout`, in seconds, and its upper bound (`UserRequestSchemas.ts:385`).
pub const AFK_TIMEOUT_MAX: u32 = 600;
/// Lower bound of `afk_timeout`, in seconds.
pub const AFK_TIMEOUT_MIN: u32 = 60;

/// The signed-in user's settings, as the server sent them.
///
/// The JSON is private: read it through the accessors, change it with
/// [`apply`](Self::apply). Code outside this crate cannot index it by name:
///
/// ```compile_fail
/// let settings = fluxer_proto::UserSettings::default();
/// let _ = settings.0;
/// ```
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(transparent)]
pub struct UserSettings(Value);

impl From<Value> for UserSettings {
    fn from(value: Value) -> Self {
        Self(value)
    }
}

impl UserSettings {
    /// The members of the server's schema (`sch/domains/user/UserRequestSchemas.ts:347-463`)
    /// this client has no accessor for. They are kept, and sent back unchanged, but never
    /// read.
    pub const NOT_READ: &'static [&'static str] = &[
        // Bitfield of settings flags; nothing in the original's settings reads it.
        "flags",
        // Guild folders are the guild rail's, not a setting of this sub-project.
        "guild_folders",
        // Sensitive media filters: out of scope (spec §4.2).
        "sensitive_content_friend_dm_filter",
        "sensitive_content_non_friend_dm_filter",
        "sensitive_content_guild_filter",
        // The iOS app's; this client is not it.
        "allow_mature_content_on_ios",
        // Written by the privacy set-up flow, which this client does not have.
        "privacy_setup_version",
        // Staff only.
        "suppress_unprivileged_self_mentions",
        "suppress_unprivileged_self_mentions_bypass_user_ids",
        "staff_dm_access_user_ids",
        // Request only: never in an answer; written as a member of the patch.
        "synced_preferences_base_hash",
    ];

    /// Overlays the members `patch` sets, as the server's answer will (a member set to `null`
    /// in the patch becomes `null`); every other member is kept. Settings that are not a JSON
    /// object become one.
    pub fn apply(&mut self, patch: &UserSettingsPatch) {
        let Ok(Value::Object(members)) = serde_json::to_value(patch) else {
            return;
        };
        if !self.0.is_object() {
            self.0 = Value::Object(serde_json::Map::new());
        }
        if let Value::Object(settings) = &mut self.0 {
            settings.extend(members);
        }
    }

    /// Guild ids in the order of the guild rail. Empty if the setting is missing; entries
    /// that are not ids are skipped.
    #[must_use]
    pub fn guild_positions(&self) -> Vec<Snowflake> {
        self.ids("guild_positions")
    }

    /// `theme`. [`Theme::Dark`], the server's default, when missing or not a theme this
    /// client knows.
    #[must_use]
    pub fn theme(&self) -> Theme {
        self.0
            .get("theme")
            .and_then(Value::as_str)
            .map(Theme::from_wire)
            .unwrap_or_default()
    }

    /// `locale`, the interface language (`"en-US"`, …); `None` when missing or not a string.
    #[must_use]
    pub fn locale(&self) -> Option<&str> {
        self.0.get("locale")?.as_str()
    }

    /// `regional_format`: how dates, times and numbers are written. `null`, missing, not a
    /// string or not of the server's pattern ([`RegionalFormat::PATTERN`]) reads as
    /// [`RegionalFormat::SameAsLanguage`], the server's default (`UserSettings.ts:244`).
    #[must_use]
    pub fn regional_format(&self) -> RegionalFormat {
        self.0
            .get("regional_format")
            .and_then(Value::as_str)
            .and_then(RegionalFormat::from_wire)
            .unwrap_or_default()
    }

    /// `time_format`. [`TimeFormat::Auto`] when missing or out of range.
    #[must_use]
    pub fn time_format(&self) -> TimeFormat {
        self.number("time_format")
            .map(TimeFormat::from_wire)
            .unwrap_or_default()
    }

    /// `timestamp_format`. [`TimestampFormat::Auto`] when missing or out of range.
    #[must_use]
    pub fn timestamp_format(&self) -> TimestampFormat {
        self.number("timestamp_format")
            .map(TimestampFormat::from_wire)
            .unwrap_or_default()
    }

    /// `profile_privacy`. [`ProfilePrivacy::AllGuilds`] when missing or out of range.
    #[must_use]
    pub fn profile_privacy(&self) -> ProfilePrivacy {
        self.number("profile_privacy")
            .map(ProfilePrivacy::from_wire)
            .unwrap_or_default()
    }

    /// `friend_source_flags`. When missing or not a 32-bit number, the server's default for
    /// an account that is (`adult`) or is not an adult
    /// ([`FriendSourceFlags::server_default`]).
    #[must_use]
    pub fn friend_source_flags(&self, adult: bool) -> FriendSourceFlags {
        self.bits("friend_source_flags").map_or_else(
            || FriendSourceFlags::server_default(adult),
            FriendSourceFlags::from_bits_retain,
        )
    }

    /// `incoming_call_flags`. Friends only when missing or not a 32-bit number.
    #[must_use]
    pub fn incoming_call_flags(&self) -> IncomingCallFlags {
        self.bits("incoming_call_flags").map_or(
            IncomingCallFlags::SERVER_DEFAULT,
            IncomingCallFlags::from_bits_retain,
        )
    }

    /// `group_dm_add_permission_flags`. Friends only when missing or not a 32-bit number.
    #[must_use]
    pub fn group_dm_add_permission_flags(&self) -> GroupDmAddFlags {
        self.bits("group_dm_add_permission_flags").map_or(
            GroupDmAddFlags::SERVER_DEFAULT,
            GroupDmAddFlags::from_bits_retain,
        )
    }

    /// `default_guilds_restricted`: direct messages from members of a newly joined community
    /// are off. When missing, the server's default: on unless the account is an adult.
    #[must_use]
    pub fn default_guilds_restricted(&self, adult: bool) -> bool {
        self.flag("default_guilds_restricted", !adult)
    }

    /// `bot_default_guilds_restricted`: the same for bots. `false` when missing.
    #[must_use]
    pub fn bot_default_guilds_restricted(&self) -> bool {
        self.flag("bot_default_guilds_restricted", false)
    }

    /// `restricted_guilds`: communities whose members may not send direct messages. Empty
    /// when missing or `null` (the server sends `null` for none); entries that are not ids
    /// are skipped.
    #[must_use]
    pub fn restricted_guilds(&self) -> Vec<Snowflake> {
        self.ids("restricted_guilds")
    }

    /// `bot_restricted_guilds`: the same for bots.
    #[must_use]
    pub fn bot_restricted_guilds(&self) -> Vec<Snowflake> {
        self.ids("bot_restricted_guilds")
    }

    /// `default_share_voice_activity`: new friends see the user's voice activity. `true`
    /// when missing. Read only here: it is written by its own route.
    #[must_use]
    pub fn default_share_voice_activity(&self) -> bool {
        self.flag("default_share_voice_activity", true)
    }

    /// `animate_emoji`. `true` when missing.
    #[must_use]
    pub fn animate_emoji(&self) -> bool {
        self.flag("animate_emoji", true)
    }

    /// `animate_stickers` (`StickerAnimationOptions`): 0 always, 1 on interaction, 2 never.
    /// 0, the server's default, when missing or out of range.
    #[must_use]
    pub fn animate_stickers(&self) -> u8 {
        self.number("animate_stickers")
            .and_then(|value| u8::try_from(value).ok())
            .filter(|value| *value <= 2)
            .unwrap_or(0)
    }

    /// `message_display_compact`: the dense message layout. `false` when missing.
    #[must_use]
    pub fn message_display_compact(&self) -> bool {
        self.flag("message_display_compact", false)
    }

    /// `gif_auto_play` ("Automatically play GIFs when Fluxer is focused", Settings →
    /// Accessibility → Animation): whether GIFs, and with them guild and user banners, play
    /// without being hovered. `true` when missing or not a boolean, the server's default
    /// (`fluxer_app/src/features/user/state/UserSettings.ts:311`).
    #[must_use]
    pub fn gif_auto_play(&self) -> bool {
        self.0
            .get("gif_auto_play")
            .and_then(Value::as_bool)
            .unwrap_or(true)
    }

    /// `synced_preferences`, decoded. Absent, `null` or not a string reads as the empty
    /// snapshot; a string that does not decode is an error, and the caller must then not
    /// write preferences back (it would clobber the account's other devices' fields).
    pub fn synced_prefs(&self) -> Result<SyncedPreferences, PrefsError> {
        match self.0.get("synced_preferences").and_then(Value::as_str) {
            Some(encoded) => SyncedPreferences::decode(encoded),
            None => Ok(SyncedPreferences::default()),
        }
    }

    /// "Remove tracking parameters from links" (synced preference `sanitize_urls`, field 82).
    /// `false` when unset or unreadable, the protobuf default the original uses.
    #[must_use]
    pub fn sanitize_urls(&self) -> bool {
        self.synced_prefs().is_ok_and(|prefs| prefs.sanitize_urls)
    }

    /// `render_embeds`: show link previews and rich embeds. `true` when missing or not a
    /// boolean, the original's default (`fluxer_app/src/features/user/state/UserSettings.ts:312`).
    #[must_use]
    pub fn render_embeds(&self) -> bool {
        self.flag("render_embeds", true)
    }

    /// `inline_attachment_media`: show uploaded images and videos in the message, not as file
    /// rows. `true` when missing (`UserSettings.ts:309`).
    #[must_use]
    pub fn inline_attachment_media(&self) -> bool {
        self.flag("inline_attachment_media", true)
    }

    /// `inline_embed_media`: show the media of link previews. `true` when missing
    /// (`UserSettings.ts:310`).
    #[must_use]
    pub fn inline_embed_media(&self) -> bool {
        self.flag("inline_embed_media", true)
    }

    /// `render_reactions`: show the reactions row. `true` when missing (`UserSettings.ts:313`).
    #[must_use]
    pub fn render_reactions(&self) -> bool {
        self.flag("render_reactions", true)
    }

    /// `render_spoilers`: when spoilers are revealed. [`RenderSpoilers::OnClick`] when missing
    /// or not a known value (`UserSettings.ts:316`).
    #[must_use]
    pub fn render_spoilers(&self) -> RenderSpoilers {
        self.0
            .get("render_spoilers")
            .and_then(Value::as_u64)
            .and_then(RenderSpoilers::from_wire)
            .unwrap_or_default()
    }

    /// Whether `synced_preferences` is present: a string, or `null`, which is the empty
    /// snapshot (the server stores and sends the empty one as `null`,
    /// `fork:fluxer_api/src/api/models/UserSettings.ts:167`; the original reads it so,
    /// `fork:fluxer_app/src/features/user/state/UserSettings.ts:808-813`). Settings without
    /// it say nothing about the synced preferences.
    #[must_use]
    pub fn has_synced_preferences(&self) -> bool {
        self.0
            .get("synced_preferences")
            .is_some_and(|value| value.is_string() || value.is_null())
    }

    /// `synced_preferences`: the account-wide client preferences, a base64 protobuf snapshot
    /// (picker frecency and favourites, skin tone, favourite GIFs, …). `None` when missing, not
    /// a string, or empty (nothing synced yet).
    #[must_use]
    pub fn synced_preferences(&self) -> Option<&str> {
        self.0
            .get("synced_preferences")
            .and_then(Value::as_str)
            .filter(|text| !text.is_empty())
    }

    /// The status the user chose (`status`). [`UserStatus::Online`], the server's default,
    /// when missing or not a string.
    #[must_use]
    pub fn status(&self) -> UserStatus {
        self.0
            .get("status")
            .and_then(Value::as_str)
            .map_or(UserStatus::Online, UserStatus::from)
    }

    /// When the chosen status reverts (`status_resets_at`); `None` when it does not, or when
    /// the value is not a timestamp.
    #[must_use]
    pub fn status_resets_at(&self) -> Option<Timestamp> {
        self.0.get("status_resets_at")?.as_str()?.parse().ok()
    }

    /// What the status reverts to at [`status_resets_at`](Self::status_resets_at).
    #[must_use]
    pub fn status_resets_to(&self) -> Option<UserStatus> {
        self.0
            .get("status_resets_to")?
            .as_str()
            .map(UserStatus::from)
    }

    /// The user's custom status; `None` when unset or unreadable
    /// ([`CustomStatus::from_json`]).
    #[must_use]
    pub fn custom_status(&self) -> Option<CustomStatus> {
        CustomStatus::from_json(self.0.get("custom_status")?)
    }

    /// `afk_timeout`: seconds without input before the user is away. [`AFK_TIMEOUT_MAX`]
    /// (600) when missing or not a number; clamped to the server's 60–600.
    #[must_use]
    pub fn afk_timeout(&self) -> u32 {
        self.0
            .get("afk_timeout")
            .and_then(Value::as_i64)
            .map_or(AFK_TIMEOUT_MAX, |seconds| {
                let clamped = seconds.clamp(i64::from(AFK_TIMEOUT_MIN), i64::from(AFK_TIMEOUT_MAX));
                u32::try_from(clamped).unwrap_or(AFK_TIMEOUT_MAX)
            })
    }

    /// `trusted_domains`: hosts whose links open without the external-link warning (`"*"`
    /// trusts all). Entries that are not strings are skipped; empty when missing.
    #[must_use]
    pub fn trusted_domains(&self) -> Vec<String> {
        self.0
            .get("trusted_domains")
            .and_then(Value::as_array)
            .map(|domains| {
                domains
                    .iter()
                    .filter_map(|domain| domain.as_str().map(str::to_owned))
                    .collect()
            })
            .unwrap_or_default()
    }

    /// `default_hide_muted_channels`: "Hide muted channels by default"; the server copies it
    /// into a new guild's settings on join (`S/user/UserRequestSchemas.ts:387`). `false` when
    /// missing.
    #[must_use]
    pub fn default_hide_muted_channels(&self) -> bool {
        self.flag("default_hide_muted_channels", false)
    }

    /// `developer_mode`: shows "Copy ID" rows. `false` when missing.
    #[must_use]
    pub fn developer_mode(&self) -> bool {
        self.flag("developer_mode", false)
    }

    fn flag(&self, key: &str, default: bool) -> bool {
        self.0.get(key).and_then(Value::as_bool).unwrap_or(default)
    }

    fn number(&self, key: &str) -> Option<u64> {
        self.0.get(key)?.as_u64()
    }

    fn bits(&self, key: &str) -> Option<u32> {
        u32::try_from(self.number(key)?).ok()
    }

    fn ids(&self, key: &str) -> Vec<Snowflake> {
        self.0
            .get(key)
            .and_then(Value::as_array)
            .map(|ids| {
                ids.iter()
                    .filter_map(|id| id.as_str()?.parse().ok())
                    .collect()
            })
            .unwrap_or_default()
    }
}

/// `regional_format`: the locale dates, times and numbers are written in
/// (`fork:packages/schema/src/primitives/LocaleSchema.ts:61-67`,
/// `fork:packages/constants/src/Locales.ts:77-78`). On the wire `null`, `"system"` or a tag
/// such as `"fr-CA"`.
#[derive(Clone, Debug, Default, PartialEq, Eq, Hash)]
pub enum RegionalFormat {
    /// `null`: "Same as language", the interface language's format.
    #[default]
    SameAsLanguage,
    /// `"system"`: "System format", the device's locale.
    System,
    /// A tag of the server's pattern (`"fr-CA"`, `"es-419"`).
    Tag(String),
}

impl RegionalFormat {
    /// `REGIONAL_FORMAT_PATTERN`, as the server checks it: `"system"`, or two or three
    /// lowercase ASCII letters, `-`, then two uppercase ASCII letters or three digits.
    pub const PATTERN: &'static str = r"^(?:system|[a-z]{2,3}-(?:[A-Z]{2}|\d{3}))$";

    /// `REGIONAL_FORMAT_SYSTEM`.
    pub const SYSTEM: &'static str = "system";

    /// The format a non-null wire value names; `None` when it does not match
    /// [`PATTERN`](Self::PATTERN) (the server refuses it).
    #[must_use]
    pub fn from_wire(value: &str) -> Option<Self> {
        if value == Self::SYSTEM {
            return Some(Self::System);
        }
        Self::is_tag(value).then(|| Self::Tag(value.to_owned()))
    }

    /// The wire value: `None` for `null`.
    #[must_use]
    pub fn to_wire(&self) -> Option<&str> {
        match self {
            Self::SameAsLanguage => None,
            Self::System => Some(Self::SYSTEM),
            Self::Tag(tag) => Some(tag.as_str()),
        }
    }

    /// Whether `value` is the tag part of [`PATTERN`](Self::PATTERN).
    fn is_tag(value: &str) -> bool {
        let Some((language, region)) = value.split_once('-') else {
            return false;
        };
        (2..=3).contains(&language.len())
            && language.bytes().all(|byte| byte.is_ascii_lowercase())
            && match region.len() {
                2 => region.bytes().all(|byte| byte.is_ascii_uppercase()),
                3 => region.bytes().all(|byte| byte.is_ascii_digit()),
                _ => false,
            }
    }
}

impl Serialize for RegionalFormat {
    fn serialize<S: Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
        self.to_wire().serialize(serializer)
    }
}

/// `null` is [`RegionalFormat::SameAsLanguage`]; a string that does not match the pattern is
/// an error (as the server's schema refuses it).
impl<'de> Deserialize<'de> for RegionalFormat {
    fn deserialize<D: Deserializer<'de>>(deserializer: D) -> Result<Self, D::Error> {
        match Option::<String>::deserialize(deserializer)? {
            None => Ok(Self::SameAsLanguage),
            Some(value) => Self::from_wire(&value).ok_or_else(|| {
                serde::de::Error::invalid_value(
                    serde::de::Unexpected::Str(&value),
                    &"null, \"system\" or a tag such as \"fr-CA\"",
                )
            }),
        }
    }
}

/// When spoilers are revealed (`render_spoilers`, `RenderSpoilers` in
/// `fork:packages/constants/src/UserConstants.ts:258-262`).
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash)]
pub enum RenderSpoilers {
    /// Revealed when clicked (the default).
    #[default]
    OnClick,
    /// Revealed for moderators of the guild, on click for everyone else.
    IfModerator,
    /// Always revealed.
    Always,
}

impl RenderSpoilers {
    /// The wire value: 0 always, 1 on click, 2 if moderator.
    #[must_use]
    pub fn to_wire(self) -> u8 {
        match self {
            Self::Always => 0,
            Self::OnClick => 1,
            Self::IfModerator => 2,
        }
    }

    /// The setting for a wire value; `None` for a value this client does not know.
    #[must_use]
    pub fn from_wire(value: u64) -> Option<Self> {
        match value {
            0 => Some(Self::Always),
            1 => Some(Self::OnClick),
            2 => Some(Self::IfModerator),
            _ => None,
        }
    }
}

impl Serialize for RenderSpoilers {
    fn serialize<S: Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
        serializer.serialize_u8(self.to_wire())
    }
}

impl<'de> Deserialize<'de> for RenderSpoilers {
    fn deserialize<D: Deserializer<'de>>(deserializer: D) -> Result<Self, D::Error> {
        let value = u64::deserialize(deserializer)?;
        Self::from_wire(value).ok_or_else(|| {
            serde::de::Error::invalid_value(serde::de::Unexpected::Unsigned(value), &"0, 1 or 2")
        })
    }
}

/// A present `regional_format` member, `null` included, is `Some`.
fn regional_format_member<'de, D: Deserializer<'de>>(
    deserializer: D,
) -> Result<Option<RegionalFormat>, D::Error> {
    RegionalFormat::deserialize(deserializer).map(Some)
}

/// Body of `PATCH /users/@me/settings` (`UserSettingsUpdateRequest`,
/// `sch/domains/user/UserRequestSchemas.ts:347-463`): only the fields that are set go out.
/// The answer is the full [`UserSettings`].
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct UserSettingsPatch {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub inline_attachment_media: Option<bool>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub inline_embed_media: Option<bool>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub gif_auto_play: Option<bool>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub render_embeds: Option<bool>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub render_reactions: Option<bool>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub animate_emoji: Option<bool>,
    /// `StickerAnimationOptions`: 0 always, 1 on interaction, 2 never.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub animate_stickers: Option<u8>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub render_spoilers: Option<RenderSpoilers>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub message_display_compact: Option<bool>,
    /// The new base64 protobuf snapshot; `Some(None)` sends `null`, the empty snapshot
    /// (`fork:fluxer_app/src/features/user/state/UserSettings.ts:1097-1098`).
    #[serde(
        default,
        deserialize_with = "super::present",
        skip_serializing_if = "Option::is_none"
    )]
    pub synced_preferences: Option<Option<String>>,
    /// Lowercase hex SHA-256 of the decoded snapshot the change was built on, as last received;
    /// on a mismatch the server writes nothing and answers `SYNCED_PREFERENCES_CONFLICT`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub synced_preferences_base_hash: Option<String>,
    /// The chosen status. The original always sends it with both reset fields
    /// (`fork:fluxer_app/src/features/user/state/StatusExpiry.ts:109-139`).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub status: Option<UserStatus>,
    /// `Some(None)` sends `null`: the status does not revert.
    #[serde(
        default,
        deserialize_with = "super::present",
        skip_serializing_if = "Option::is_none"
    )]
    pub status_resets_at: Option<Option<Timestamp>>,
    /// `Some(None)` sends `null`.
    #[serde(
        default,
        deserialize_with = "super::present",
        skip_serializing_if = "Option::is_none"
    )]
    pub status_resets_to: Option<Option<UserStatus>>,
    /// `Some(None)` sends `null` and clears the custom status.
    #[serde(
        default,
        deserialize_with = "super::present",
        skip_serializing_if = "Option::is_none"
    )]
    pub custom_status: Option<Option<CustomStatus>>,
    /// The whole list (the server replaces it); at most 1000 hosts.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub trusted_domains: Option<Vec<String>>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub default_hide_muted_channels: Option<bool>,
    /// Seconds without input before push notifications go to the user's other devices, 60–600
    /// (`UserRequestSchemas.ts:380`).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub afk_timeout: Option<u32>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub theme: Option<Theme>,
    /// The interface language, one of the original's 44 codes (`"fr"`, `"en-US"`; the
    /// server refuses others, `LocaleSchema`).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub locale: Option<String>,
    /// `Some(RegionalFormat::SameAsLanguage)` sends `null`.
    #[serde(
        default,
        deserialize_with = "regional_format_member",
        skip_serializing_if = "Option::is_none"
    )]
    pub regional_format: Option<RegionalFormat>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub time_format: Option<TimeFormat>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub timestamp_format: Option<TimestampFormat>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub developer_mode: Option<bool>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub profile_privacy: Option<ProfilePrivacy>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub friend_source_flags: Option<FriendSourceFlags>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub incoming_call_flags: Option<IncomingCallFlags>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub group_dm_add_permission_flags: Option<GroupDmAddFlags>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub default_guilds_restricted: Option<bool>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub bot_default_guilds_restricted: Option<bool>,
    /// The whole list (the server replaces it).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub restricted_guilds: Option<Vec<Snowflake>>,
    /// The whole list (the server replaces it).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub bot_restricted_guilds: Option<Vec<Snowflake>>,
}
