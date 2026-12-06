//! Community templates (#1533): the public template document a Discord server template link
//! leads to, as the client reads it, and the `template` of `POST /guilds`
//! (`TemplateSerializedGuild`, `fork:packages/schema/src/domains/guild/GuildTemplateSchemas.ts`)
//! the server builds the community from in that one request
//! (`fork:fluxer_api/src/api/guild/services/data/GuildOperationsService.ts`,
//! `buildTemplateEntities`).
//!
//! - [`TemplateCode`]: a code checked against `^[A-Za-z0-9]{1,64}$` (the desktop app's
//!   `isOtherPlatformTemplateCode`); the only way into a template address, so the address
//!   cannot be steered to another path or host.
//! - [`TemplateDocument::parse`]: the foreign document, read tolerantly and with bounds.
//!   It is not Fluxer data: every field may be missing, of another type or hostile. An entry
//!   that cannot be read costs that entry ([`SourceGuild::unreadable_channels`]); lists are
//!   read up to [`MAX_READ_CHANNELS`] and [`MAX_READ_ROLES`] entries, the rest only counted;
//!   texts are cut at [`MAX_READ_TEXT`] characters. It never panics.
//! - [`TemplateSerializedGuild`]: what the client sends, already inside the server's schema
//!   (names at most 100 UTF-16 units, the list limits, numeric ids as strings), so the
//!   server never refuses the whole template for one field.
//! - [`TemplateFetchError`]: why the document could not be had.

use serde::{Deserialize, Serialize};
use serde_json::{Map, Value};

/// The longest template code (`OTHER_PLATFORM_TEMPLATE_CODE_PATTERN`).
pub const TEMPLATE_CODE_MAX: usize = 64;

/// The largest template document read (`MAX_TEMPLATE_RESPONSE_BYTES` of the desktop app).
pub const MAX_TEMPLATE_BYTES: usize = 4 * 1024 * 1024;

/// How many channels of a document are read; the rest are only counted
/// ([`SourceGuild::channels_beyond`]). Twice the server's `MAX_GUILD_CHANNELS`.
pub const MAX_READ_CHANNELS: usize = 1000;
/// How many roles of a document are read; the rest are only counted. Twice the server's
/// `MAX_GUILD_ROLES`.
pub const MAX_READ_ROLES: usize = 500;
/// How many permission overwrites of one channel are read.
pub const MAX_READ_OVERWRITES: usize = 500;
/// How many forum tags of one channel are read.
pub const MAX_READ_TAGS: usize = 100;
/// The longest text read from a document, in characters; longer ones are cut there (the
/// mapping cuts them again to the server's limits and says so).
pub const MAX_READ_TEXT: usize = 8192;

/// The server's limits on a template (`LimitConstants.ts`, `GuildTemplateSchemas.ts`).
pub mod limits {
    /// `MAX_GUILD_CHANNELS`: more channels refuse the whole template.
    pub const MAX_CHANNELS: usize = 500;
    /// `MAX_GUILD_ROLES`, `@everyone` included: more roles refuse the whole template; also
    /// the most overwrites of one channel.
    pub const MAX_ROLES: usize = 250;
    /// `TEMPLATE_NAME_MAX_LENGTH`, in UTF-16 units: channel, role and forum tag names.
    pub const NAME_MAX: usize = 100;
    /// `CHANNEL_TOPIC_MAX_LENGTH`: what the server keeps of a text or voice channel's topic.
    pub const TOPIC_MAX: usize = 1024;
    /// `FORUM_TOPIC_MAX_LENGTH`: a forum or media channel's guidelines.
    pub const FORUM_TOPIC_MAX: usize = 4096;
    /// `CHANNEL_RATE_LIMIT_PER_USER_MAX`, seconds.
    pub const SLOWMODE_MAX: u32 = 21_600;
    /// `TEMPLATE_EMOJI_NAME_MAX_LENGTH`.
    pub const EMOJI_NAME_MAX: usize = 64;
    /// `TEMPLATE_FORUM_TAGS_MAX`.
    pub const FORUM_TAGS_MAX: usize = 100;
    /// `default_tag_setting`'s `max(32)`.
    pub const TAG_SETTING_MAX: usize = 32;
    /// `ColorType`'s maximum.
    pub const COLOR_MAX: u32 = 0xFF_FFFF;
    /// `Int32Type`'s maximum: a channel's position.
    pub const POSITION_MAX: i64 = 2_147_483_647;
}

/// A template code: 1 to 64 ASCII letters and digits, nothing else.
#[derive(Clone, Debug, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub struct TemplateCode(String);

impl TemplateCode {
    /// `raw` when it is a template code, exactly (no trimming).
    #[must_use]
    pub fn new(raw: &str) -> Option<Self> {
        let valid = (1..=TEMPLATE_CODE_MAX).contains(&raw.len())
            && raw.bytes().all(|byte| byte.is_ascii_alphanumeric());
        valid.then(|| Self(raw.to_owned()))
    }

    #[must_use]
    pub fn as_str(&self) -> &str {
        &self.0
    }
}

impl std::fmt::Display for TemplateCode {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(&self.0)
    }
}

/// Why the template document could not be had. No variant carries a URL or the body.
#[derive(Clone, Copy, Debug, PartialEq, Eq, thiserror::Error)]
pub enum TemplateFetchError {
    /// The code is not a template code; nothing was sent.
    #[error("not a template code")]
    InvalidCode,
    /// 404: no such template, or it expired.
    #[error("no such template")]
    NotFound,
    /// 429: try again later (`Retry-After`, in seconds, when the answer said).
    #[error("template lookups are limited right now")]
    RateLimited { retry_after_secs: Option<u32> },
    /// Another status, a redirect (never followed) included.
    #[error("the template host answered {0}")]
    Status(u16),
    /// No answer: offline, refused, timed out, TLS.
    #[error("the template host could not be reached")]
    Network,
    /// The answer is larger than [`MAX_TEMPLATE_BYTES`].
    #[error("the template is too large")]
    TooLarge,
    /// The answer is not a template document.
    #[error("the template could not be read")]
    Unreadable,
}

/// Why a document is not a template document.
#[derive(Clone, Copy, Debug, PartialEq, Eq, thiserror::Error)]
pub enum DocumentError {
    #[error("the template is too large")]
    TooLarge,
    /// Not JSON (or nested deeper than the JSON reader allows).
    #[error("not JSON")]
    NotJson,
    /// JSON, but without a source guild with role and channel lists.
    #[error("not a template")]
    NotATemplate,
}

/// A template document, as far as it could be read.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct TemplateDocument {
    pub code: String,
    /// The template's own name.
    pub name: String,
    pub description: Option<String>,
    /// `serialized_source_guild`.
    pub source: SourceGuild,
}

/// `serialized_source_guild`: the structure of the server the template was made from.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct SourceGuild {
    pub name: String,
    pub description: Option<String>,
    pub verification_level: Option<i64>,
    pub default_message_notifications: Option<i64>,
    pub explicit_content_filter: Option<i64>,
    pub afk_timeout: Option<i64>,
    pub system_channel_id: Option<String>,
    pub system_channel_flags: Option<i64>,
    /// In the document's order (the lowest role first).
    pub roles: Vec<SourceRole>,
    pub channels: Vec<SourceChannel>,
    /// Roles past [`MAX_READ_ROLES`], counted only.
    pub roles_beyond: usize,
    /// Channels past [`MAX_READ_CHANNELS`], counted only.
    pub channels_beyond: usize,
    /// Role entries that could not be read (no usable id, not an object).
    pub unreadable_roles: usize,
    /// Channel entries that could not be read (no usable id or type, not an object).
    pub unreadable_channels: usize,
}

/// A role of the template.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct SourceRole {
    /// The template-local id, digits.
    pub id: String,
    pub name: String,
    /// `permissions_new`, else `permissions`; `None` when neither could be read.
    pub permissions: Option<u64>,
    /// A permissions value was given but could not be read (not a decimal string or a
    /// number that fits in 64 bits).
    pub permissions_unreadable: bool,
    pub color: Option<i64>,
    pub hoist: bool,
    pub mentionable: bool,
    pub unicode_emoji: Option<String>,
}

/// A channel or category of the template.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct SourceChannel {
    /// The template-local id, digits.
    pub id: String,
    /// The channel type as the document gives it.
    pub kind: i64,
    pub name: String,
    pub topic: Option<String>,
    pub position: i64,
    pub parent_id: Option<String>,
    pub bitrate: Option<i64>,
    pub user_limit: Option<i64>,
    pub nsfw: bool,
    pub rate_limit_per_user: Option<i64>,
    pub overwrites: Vec<SourceOverwrite>,
    /// Overwrites past [`MAX_READ_OVERWRITES`] or unreadable, counted only.
    pub overwrites_dropped: usize,
    pub available_tags: Vec<SourceForumTag>,
    pub default_reaction_emoji: Option<String>,
    pub default_sort_order: Option<i64>,
    pub default_forum_layout: Option<i64>,
    pub default_tag_setting: Option<String>,
    pub default_thread_rate_limit_per_user: Option<i64>,
    pub default_auto_archive_duration: Option<i64>,
    pub flags: Option<i64>,
}

/// A permission overwrite of a template channel.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct SourceOverwrite {
    /// The template-local id of the role (or member) it is for.
    pub id: String,
    pub kind: OverwriteKind,
    pub allow: u64,
    pub deny: u64,
    /// How many of `allow` and `deny` were given but could not be read (each read as 0).
    pub unreadable: u8,
}

/// Whom an overwrite is for (`0`/`"role"`, `1`/`"member"`).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum OverwriteKind {
    Role,
    Member,
    Other,
}

/// A forum or media channel's tag.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct SourceForumTag {
    pub name: String,
    pub moderated: bool,
    /// A unicode emoji; a custom one (`emoji_id`) is never carried over.
    pub emoji_name: Option<String>,
}

impl TemplateDocument {
    /// Reads `bytes` as a template document (the template address's answer, or what the user
    /// pasted). Tolerant: see the module documentation.
    ///
    /// # Errors
    ///
    /// [`DocumentError::TooLarge`] past [`MAX_TEMPLATE_BYTES`], [`DocumentError::NotJson`],
    /// [`DocumentError::NotATemplate`] without a source guild holding role and channel lists.
    pub fn parse(bytes: &[u8]) -> Result<Self, DocumentError> {
        if bytes.len() > MAX_TEMPLATE_BYTES {
            return Err(DocumentError::TooLarge);
        }
        let value: Value = serde_json::from_slice(bytes).map_err(|_| DocumentError::NotJson)?;
        let Value::Object(root) = value else {
            return Err(DocumentError::NotATemplate);
        };
        let Some(Value::Object(source)) = root.get("serialized_source_guild") else {
            return Err(DocumentError::NotATemplate);
        };
        let (Some(Value::Array(roles)), Some(Value::Array(channels))) =
            (source.get("roles"), source.get("channels"))
        else {
            return Err(DocumentError::NotATemplate);
        };
        let mut guild = SourceGuild {
            name: text(source, "name").unwrap_or_default(),
            description: text(source, "description"),
            verification_level: integer(source, "verification_level"),
            default_message_notifications: integer(source, "default_message_notifications"),
            explicit_content_filter: integer(source, "explicit_content_filter"),
            afk_timeout: integer(source, "afk_timeout"),
            system_channel_id: source.get("system_channel_id").and_then(entity_id),
            system_channel_flags: integer(source, "system_channel_flags"),
            roles_beyond: roles.len().saturating_sub(MAX_READ_ROLES),
            channels_beyond: channels.len().saturating_sub(MAX_READ_CHANNELS),
            ..SourceGuild::default()
        };
        for role in roles.iter().take(MAX_READ_ROLES) {
            match read_role(role) {
                Some(role) => guild.roles.push(role),
                None => guild.unreadable_roles += 1,
            }
        }
        for channel in channels.iter().take(MAX_READ_CHANNELS) {
            match read_channel(channel) {
                Some(channel) => guild.channels.push(channel),
                None => guild.unreadable_channels += 1,
            }
        }
        Ok(Self {
            code: text(&root, "code").unwrap_or_default(),
            name: text(&root, "name").unwrap_or_default(),
            description: text(&root, "description"),
            source: guild,
        })
    }
}

fn read_role(value: &Value) -> Option<SourceRole> {
    let Value::Object(role) = value else {
        return None;
    };
    let id = role.get("id").and_then(entity_id)?;
    let permissions = role
        .get("permissions_new")
        .and_then(bitfield)
        .or_else(|| role.get("permissions").and_then(bitfield));
    let given = ["permissions_new", "permissions"]
        .iter()
        .any(|key| role.get(*key).is_some_and(|value| !value.is_null()));
    Some(SourceRole {
        id,
        name: text(role, "name").unwrap_or_default(),
        permissions,
        permissions_unreadable: given && permissions.is_none(),
        color: integer(role, "color"),
        hoist: flag(role, "hoist"),
        mentionable: flag(role, "mentionable"),
        unicode_emoji: text(role, "unicode_emoji"),
    })
}

fn read_channel(value: &Value) -> Option<SourceChannel> {
    let Value::Object(channel) = value else {
        return None;
    };
    let id = channel.get("id").and_then(entity_id)?;
    let kind = integer(channel, "type")?;
    let (overwrites, overwrites_dropped) = match channel.get("permission_overwrites") {
        Some(Value::Array(list)) => {
            let read: Vec<SourceOverwrite> = list
                .iter()
                .take(MAX_READ_OVERWRITES)
                .filter_map(read_overwrite)
                .collect();
            let dropped = list.len() - read.len();
            (read, dropped)
        }
        _ => (Vec::new(), 0),
    };
    let available_tags = match channel.get("available_tags") {
        Some(Value::Array(list)) => list
            .iter()
            .take(MAX_READ_TAGS)
            .filter_map(|tag| {
                let Value::Object(tag) = tag else {
                    return None;
                };
                Some(SourceForumTag {
                    name: text(tag, "name")?,
                    moderated: flag(tag, "moderated"),
                    emoji_name: text(tag, "emoji_name"),
                })
            })
            .collect(),
        _ => Vec::new(),
    };
    let default_reaction_emoji = match channel.get("default_reaction_emoji") {
        Some(Value::Object(emoji)) => text(emoji, "emoji_name"),
        _ => None,
    };
    Some(SourceChannel {
        id,
        kind,
        name: text(channel, "name").unwrap_or_default(),
        topic: text(channel, "topic"),
        position: integer(channel, "position").unwrap_or(0),
        parent_id: channel.get("parent_id").and_then(entity_id),
        bitrate: integer(channel, "bitrate"),
        user_limit: integer(channel, "user_limit"),
        nsfw: flag(channel, "nsfw"),
        rate_limit_per_user: integer(channel, "rate_limit_per_user"),
        overwrites,
        overwrites_dropped,
        available_tags,
        default_reaction_emoji,
        default_sort_order: integer(channel, "default_sort_order"),
        default_forum_layout: integer(channel, "default_forum_layout"),
        default_tag_setting: text(channel, "default_tag_setting"),
        default_thread_rate_limit_per_user: integer(channel, "default_thread_rate_limit_per_user"),
        default_auto_archive_duration: integer(channel, "default_auto_archive_duration"),
        flags: integer(channel, "flags"),
    })
}

fn read_overwrite(value: &Value) -> Option<SourceOverwrite> {
    let Value::Object(overwrite) = value else {
        return None;
    };
    let kind = match overwrite.get("type") {
        Some(Value::String(kind)) if kind == "role" => OverwriteKind::Role,
        Some(Value::String(kind)) if kind == "member" => OverwriteKind::Member,
        Some(Value::String(kind)) => match kind.parse::<i64>() {
            Ok(0) => OverwriteKind::Role,
            Ok(1) => OverwriteKind::Member,
            _ => OverwriteKind::Other,
        },
        Some(value) => match value.as_i64() {
            Some(0) => OverwriteKind::Role,
            Some(1) => OverwriteKind::Member,
            _ => OverwriteKind::Other,
        },
        None => OverwriteKind::Other,
    };
    let bits = |key: &str| match overwrite.get(key) {
        None | Some(Value::Null) => (0, 0),
        Some(value) => bitfield(value).map_or((0, 1), |bits| (bits, 0)),
    };
    let (allow, allow_unreadable) = bits("allow");
    let (deny, deny_unreadable) = bits("deny");
    Some(SourceOverwrite {
        id: overwrite.get("id").and_then(entity_id)?,
        kind,
        allow,
        deny,
        unreadable: allow_unreadable + deny_unreadable,
    })
}

/// A text field, cut at [`MAX_READ_TEXT`] characters; `None` when absent or not a string.
fn text(object: &Map<String, Value>, key: &str) -> Option<String> {
    match object.get(key) {
        Some(Value::String(text)) => Some(match text.char_indices().nth(MAX_READ_TEXT) {
            Some((end, _)) => text[..end].to_owned(),
            None => text.clone(),
        }),
        _ => None,
    }
}

/// An integer field (an integral float too, as JavaScript writes them); `None` otherwise.
fn integer(object: &Map<String, Value>, key: &str) -> Option<i64> {
    let value = object.get(key)?;
    value.as_i64().or_else(|| {
        value
            .as_f64()
            .filter(|float| float.fract() == 0.0 && float.abs() < 9.0e15)
            .map(|float| float as i64)
    })
}

fn flag(object: &Map<String, Value>, key: &str) -> bool {
    matches!(object.get(key), Some(Value::Bool(true)))
}

/// A template-local id: a non-negative integer, or 1 to 64 digits.
fn entity_id(value: &Value) -> Option<String> {
    match value {
        Value::Number(number) => number.as_u64().map(|id| id.to_string()),
        Value::String(id)
            if (1..=TEMPLATE_CODE_MAX).contains(&id.len())
                && id.bytes().all(|byte| byte.is_ascii_digit()) =>
        {
            Some(id.clone())
        }
        _ => None,
    }
}

/// A permission bitfield: a decimal string or a non-negative integer that fits in 64 bits.
fn bitfield(value: &Value) -> Option<u64> {
    match value {
        Value::Number(number) => number.as_u64(),
        Value::String(bits) if !bits.is_empty() && bits.bytes().all(|b| b.is_ascii_digit()) => {
            bits.parse().ok()
        }
        _ => None,
    }
}

// ---------------------------------------------------------------------------------------
// The `template` of `POST /guilds`
// ---------------------------------------------------------------------------------------

/// `TemplateSerializedGuild`: the structure the server builds the new community from.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct TemplateSerializedGuild {
    pub name: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub description: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub verification_level: Option<i64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub default_message_notifications: Option<i64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub explicit_content_filter: Option<i64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub system_channel_id: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub afk_timeout: Option<i64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub system_channel_flags: Option<i64>,
    /// The lowest role first; `@everyone` (named so, or id `"0"`) gives the community's
    /// default permissions.
    pub roles: Vec<TemplateRole>,
    pub channels: Vec<TemplateChannel>,
}

/// `TemplateRole`.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct TemplateRole {
    pub id: String,
    pub name: String,
    /// The bitfield as a decimal string, already reduced to Fluxer's permissions.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub permissions: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub color: Option<u32>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub hoist: Option<bool>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub mentionable: Option<bool>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub unicode_emoji: Option<String>,
}

/// `TemplateChannel`.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct TemplateChannel {
    pub id: String,
    /// A Fluxer channel type: 0, 2, 4, 5, 15 or 16.
    #[serde(rename = "type")]
    pub kind: u16,
    pub name: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub topic: Option<String>,
    pub position: i64,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub parent_id: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub bitrate: Option<u32>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub user_limit: Option<u32>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub nsfw: Option<bool>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub rate_limit_per_user: Option<u32>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub permission_overwrites: Vec<TemplateOverwrite>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub available_tags: Vec<TemplateForumTag>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub default_reaction_emoji: Option<TemplateReactionEmoji>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub default_sort_order: Option<i64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub default_forum_layout: Option<i64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub default_tag_setting: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub default_thread_rate_limit_per_user: Option<i64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub default_auto_archive_duration: Option<i64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub flags: Option<i64>,
}

/// A role's permission overwrite on a template channel (`type` is always 0: the server
/// keeps only role overwrites).
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct TemplateOverwrite {
    pub id: String,
    #[serde(rename = "type")]
    pub kind: u8,
    pub allow: String,
    pub deny: String,
}

/// A forum tag of a template channel.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct TemplateForumTag {
    pub name: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub moderated: Option<bool>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub emoji_name: Option<String>,
}

/// A forum's default reaction.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct TemplateReactionEmoji {
    pub emoji_name: String,
}
