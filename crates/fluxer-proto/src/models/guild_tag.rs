//! Community tags (issue #1530): a short text and a badge a community may set, which its
//! members may wear after their name.
//!
//! The shapes follow the client/server contract of 2026-11-30 (the fork's fixtures under
//! `packages/constants/fixtures/guild_tags/` are vendored into `fixtures/guild_tags/` once they
//! exist; until then these types are the contract's, kept thin so that a renamed key costs a
//! line here):
//!
//! - a user wearing a tag carries `tag: {guild_id, text, badge: {emoji_id?, emoji_name?,
//!   animated?} | null}` ([`UserTag`], on [`UserPartial`](super::UserPartial) and
//!   [`UserPrivate`](super::UserPrivate));
//! - a community carries `tag: {text, badge, invite_code?} | null` ([`GuildTag`], on
//!   [`Guild`](super::Guild)) and `nameplate_flags` bit 3
//!   ([`NameplateFlags::HIDE_OTHER_TAGS`](super::NameplateFlags::HIDE_OTHER_TAGS));
//! - `GET /guild-tags/{guild_id}` answers a [`GuildTagCard`];
//! - `PUT /guilds/{guild_id}/tag` takes a [`GuildTagRequest`], `DELETE` the same path removes
//!   it; `PUT /users/@me/guild-tag` takes a [`WearGuildTagRequest`];
//! - `GUILD_TAG_UPDATE` is a [`GuildTagUpdate`].
//!
//! Everything is read leniently: a badge that cannot be read is no badge (the tag stays), a
//! tag that cannot be read is no tag (the user, the guild or the event stays). The text is
//! kept as received; what a row shows of it is bounded by the client
//! (`flaxative_core::selectors::guild_tags`). No `Debug` here prints a guild id, a tag's text, an
//! emoji or an invite code (as the cosmetics models print no banner id or flag code): a worn
//! tag names a community the user belongs to.

use std::fmt;

use serde::de::Deserializer;
use serde::{Deserialize, Serialize, Serializer};
use serde_json::Value;

use crate::Snowflake;

/// The most characters a tag's text has (the server's rule: 1 to 4 letters or digits).
pub const TAG_TEXT_MAX: usize = 4;
/// A text read longer than this (in bytes) is not a tag: the user or guild carries none.
pub const TAG_TEXT_BYTES_MAX: usize = 256;
/// A Unicode badge longer than this (in bytes) is not a badge.
pub const BADGE_EMOJI_BYTES_MAX: usize = 64;
/// A custom badge's name longer than this (in characters) is not kept (the badge stays).
pub const BADGE_NAME_MAX: usize = 32;
/// An invite code longer than this, or with other characters than `[A-Za-z0-9_-]`, is not
/// kept.
pub const INVITE_CODE_MAX: usize = 64;

/// A tag's badge: a Unicode emoji, or a custom emoji of the community (still).
///
/// On the wire `{emoji_id?, emoji_name?, animated?}`: an id makes it custom (its name is only
/// a label), a name alone a Unicode emoji. Anything else is no badge.
#[derive(Clone, PartialEq, Eq, Hash)]
pub enum TagBadge {
    /// A Unicode emoji, as text (with its FE0F and skin tone, if any).
    Unicode(String),
    /// A custom emoji of the community, by id. `animated` is kept, but a badge is drawn still.
    Custom {
        id: Snowflake,
        name: Option<String>,
        animated: bool,
    },
}

impl fmt::Debug for TagBadge {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Unicode(_) => f.write_str("Unicode"),
            Self::Custom { .. } => f.write_str("Custom"),
        }
    }
}

/// The wire form of a badge.
#[derive(Serialize, Deserialize)]
struct WireBadge {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    emoji_id: Option<Value>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    emoji_name: Option<Value>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    animated: Option<Value>,
}

impl TagBadge {
    /// The badge `value` describes, if it is one (see the type).
    #[must_use]
    pub fn from_value(value: &Value) -> Option<TagBadge> {
        if !value.is_object() {
            return None;
        }
        let wire: WireBadge = serde_json::from_value(value.clone()).ok()?;
        let name = wire
            .emoji_name
            .as_ref()
            .and_then(Value::as_str)
            .map(str::to_owned);
        let id = wire
            .emoji_id
            .as_ref()
            .and_then(|id| serde_json::from_value::<Snowflake>(id.clone()).ok());
        if let Some(id) = id {
            let name = name.filter(|name| {
                !name.is_empty()
                    && name.chars().count() <= BADGE_NAME_MAX
                    && !name.chars().any(char::is_control)
            });
            let animated = wire
                .animated
                .as_ref()
                .and_then(Value::as_bool)
                .unwrap_or(false);
            return Some(TagBadge::Custom { id, name, animated });
        }
        if wire.emoji_id.as_ref().is_some_and(|id| !id.is_null()) {
            // An id that is not one: not a Unicode emoji either.
            return None;
        }
        name.filter(|name| is_plausible_emoji(name))
            .map(TagBadge::Unicode)
    }

    /// The wire form.
    #[must_use]
    pub fn to_value(&self) -> Value {
        let wire = match self {
            Self::Unicode(emoji) => WireBadge {
                emoji_id: None,
                emoji_name: Some(Value::String(emoji.clone())),
                animated: None,
            },
            Self::Custom { id, name, animated } => WireBadge {
                emoji_id: Some(Value::String(id.to_string())),
                emoji_name: name.clone().map(Value::String),
                animated: animated.then_some(Value::Bool(true)),
            },
        };
        serde_json::to_value(wire).unwrap_or(Value::Null)
    }
}

/// Whether `text` can be a Unicode emoji: not empty, at most [`BADGE_EMOJI_BYTES_MAX`] bytes,
/// no control character or space, and not plain ASCII (an emoji's name such as `smile` is not
/// an emoji).
#[must_use]
pub fn is_plausible_emoji(text: &str) -> bool {
    !text.is_empty()
        && text.len() <= BADGE_EMOJI_BYTES_MAX
        && !text.chars().any(|c| c.is_control() || c.is_whitespace())
        && !text.is_ascii()
}

impl Serialize for TagBadge {
    fn serialize<S: Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
        self.to_value().serialize(serializer)
    }
}

impl<'de> Deserialize<'de> for TagBadge {
    fn deserialize<D: Deserializer<'de>>(deserializer: D) -> Result<Self, D::Error> {
        let value = Value::deserialize(deserializer)?;
        TagBadge::from_value(&value).ok_or_else(|| serde::de::Error::custom("not a tag badge"))
    }
}

/// Reads a badge leniently: `null`, absent or unreadable is `None`.
fn badge_of(value: Option<&Value>) -> Option<TagBadge> {
    value.and_then(TagBadge::from_value)
}

/// A text read for a tag, if it can be one: a string, not empty, at most
/// [`TAG_TEXT_BYTES_MAX`] bytes. Kept as received otherwise (what is shown is bounded later).
fn text_of(value: Option<&Value>) -> Option<String> {
    let text = value?.as_str()?;
    (!text.is_empty() && text.len() <= TAG_TEXT_BYTES_MAX).then(|| text.to_owned())
}

/// An invite code read for a tag, if it can be one: 1 to [`INVITE_CODE_MAX`] of
/// `[A-Za-z0-9_-]` (it is pasted into a path).
#[must_use]
pub fn invite_code_of(value: Option<&Value>) -> Option<String> {
    let code = value?.as_str()?;
    (!code.is_empty()
        && code.len() <= INVITE_CODE_MAX
        && code
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || b == b'_' || b == b'-'))
    .then(|| code.to_owned())
}

/// The tag a user wears: `{guild_id, text, badge}`.
#[derive(Clone, PartialEq, Eq, Hash)]
pub struct UserTag {
    /// The community whose tag it is.
    pub guild_id: Snowflake,
    /// The text, as received.
    pub text: String,
    /// The badge, if the tag has one.
    pub badge: Option<TagBadge>,
}

impl UserTag {
    /// The tag `value` describes, if it is one: a `guild_id` that is an id and a text (see
    /// [`TAG_TEXT_BYTES_MAX`]); an unreadable badge is no badge.
    #[must_use]
    pub fn from_value(value: &Value) -> Option<UserTag> {
        let object = value.as_object()?;
        let guild_id = serde_json::from_value(object.get("guild_id")?.clone()).ok()?;
        let text = text_of(object.get("text"))?;
        Some(UserTag {
            guild_id,
            text,
            badge: badge_of(object.get("badge")),
        })
    }
}

impl fmt::Debug for UserTag {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("UserTag")
            .field(
                "text",
                &format_args!("<{} chars>", self.text.chars().count()),
            )
            .field("badge", &self.badge)
            .finish_non_exhaustive()
    }
}

impl Serialize for UserTag {
    fn serialize<S: Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
        serde_json::json!({
            "guild_id": self.guild_id.to_string(),
            "text": self.text,
            "badge": self.badge.as_ref().map_or(Value::Null, TagBadge::to_value),
        })
        .serialize(serializer)
    }
}

impl<'de> Deserialize<'de> for UserTag {
    fn deserialize<D: Deserializer<'de>>(deserializer: D) -> Result<Self, D::Error> {
        let value = Value::deserialize(deserializer)?;
        UserTag::from_value(&value).ok_or_else(|| serde::de::Error::custom("not a user tag"))
    }
}

/// `tag` of a user object (`UserPartial::tag`, `UserPrivate::tag`): absent is `None` (the
/// payload does not say), `null` is `Some(None)` (no tag), and a value that is not a tag is
/// read as `Some(None)` too (the user is kept, without a tag).
pub(crate) fn user_tag_field<'de, D: Deserializer<'de>>(
    deserializer: D,
) -> Result<Option<Option<Box<UserTag>>>, D::Error> {
    let value = Value::deserialize(deserializer)?;
    if value.is_null() {
        return Ok(Some(None));
    }
    let tag = UserTag::from_value(&value);
    if tag.is_none() {
        tracing::warn!("a user's tag could not be read; it is shown without one");
    }
    Ok(Some(tag.map(Box::new)))
}

/// The community's own tag: `{text, badge, invite_code?}`.
#[derive(Clone, PartialEq, Eq)]
pub struct GuildTag {
    /// The text, as received.
    pub text: String,
    pub badge: Option<TagBadge>,
    /// One of the community's non-expiring invites, shown as "Join" on the tag card.
    pub invite_code: Option<String>,
}

impl GuildTag {
    /// The tag `value` describes, if it is one: a text; an unreadable badge or invite code is
    /// none.
    #[must_use]
    pub fn from_value(value: &Value) -> Option<GuildTag> {
        let object = value.as_object()?;
        Some(GuildTag {
            text: text_of(object.get("text"))?,
            badge: badge_of(object.get("badge")),
            invite_code: invite_code_of(object.get("invite_code")),
        })
    }
}

impl fmt::Debug for GuildTag {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("GuildTag")
            .field(
                "text",
                &format_args!("<{} chars>", self.text.chars().count()),
            )
            .field("badge", &self.badge)
            .field("invite", &self.invite_code.is_some())
            .finish()
    }
}

impl Serialize for GuildTag {
    fn serialize<S: Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
        let mut object = serde_json::Map::new();
        object.insert("text".to_owned(), Value::String(self.text.clone()));
        object.insert(
            "badge".to_owned(),
            self.badge.as_ref().map_or(Value::Null, TagBadge::to_value),
        );
        if let Some(code) = &self.invite_code {
            object.insert("invite_code".to_owned(), Value::String(code.clone()));
        }
        Value::Object(object).serialize(serializer)
    }
}

impl<'de> Deserialize<'de> for GuildTag {
    fn deserialize<D: Deserializer<'de>>(deserializer: D) -> Result<Self, D::Error> {
        let value = Value::deserialize(deserializer)?;
        GuildTag::from_value(&value).ok_or_else(|| serde::de::Error::custom("not a guild tag"))
    }
}

/// `GET /guild-tags/{guild_id}`: what the tag card shows of a community that has a tag (any
/// logged-in user may ask; 404 when it has none).
#[derive(Clone, PartialEq, Eq)]
pub struct GuildTagCard {
    pub guild_id: Snowflake,
    pub name: String,
    /// Icon hash.
    pub icon: Option<String>,
    /// The tag (its `invite_code`, when the card has one, is [`invite_code`](Self::invite_code)).
    pub tag: GuildTag,
    pub invite_code: Option<String>,
}

impl fmt::Debug for GuildTagCard {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("GuildTagCard")
            .field("tag", &self.tag)
            .field("icon", &self.icon.is_some())
            .field("invite", &self.invite_code.is_some())
            .finish_non_exhaustive()
    }
}

impl GuildTagCard {
    /// The card `value` describes, if it is one: a `guild_id`, a `name` and a readable `tag`.
    /// `invite_code` is read at the top level, or inside `tag` when only there.
    #[must_use]
    pub fn from_value(value: &Value) -> Option<GuildTagCard> {
        let object = value.as_object()?;
        let guild_id = serde_json::from_value(object.get("guild_id")?.clone()).ok()?;
        let name = object.get("name")?.as_str()?.to_owned();
        let icon = object
            .get("icon")
            .and_then(Value::as_str)
            .filter(|icon| !icon.is_empty() && icon.len() <= 64)
            .map(str::to_owned);
        let tag = GuildTag::from_value(object.get("tag")?)?;
        let invite_code =
            invite_code_of(object.get("invite_code")).or_else(|| tag.invite_code.clone());
        Some(GuildTagCard {
            guild_id,
            name,
            icon,
            tag,
            invite_code,
        })
    }
}

impl Serialize for GuildTagCard {
    fn serialize<S: Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
        let mut tag = serde_json::to_value(&self.tag).unwrap_or(Value::Null);
        if let Some(tag) = tag.as_object_mut() {
            tag.remove("invite_code");
        }
        let mut object = serde_json::Map::new();
        object.insert(
            "guild_id".to_owned(),
            Value::String(self.guild_id.to_string()),
        );
        object.insert("name".to_owned(), Value::String(self.name.clone()));
        object.insert(
            "icon".to_owned(),
            self.icon.clone().map_or(Value::Null, Value::String),
        );
        object.insert("tag".to_owned(), tag);
        if let Some(code) = &self.invite_code {
            object.insert("invite_code".to_owned(), Value::String(code.clone()));
        }
        Value::Object(object).serialize(serializer)
    }
}

impl<'de> Deserialize<'de> for GuildTagCard {
    fn deserialize<D: Deserializer<'de>>(deserializer: D) -> Result<Self, D::Error> {
        let value = Value::deserialize(deserializer)?;
        GuildTagCard::from_value(&value)
            .ok_or_else(|| serde::de::Error::custom("not a guild tag card"))
    }
}

/// `d` of `GUILD_TAG_UPDATE`: the community's tag changed (`Some`) or was removed (`None`).
/// Every user wearing that community's tag takes the change. An unreadable `tag` reads as
/// removed.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct GuildTagUpdate {
    pub guild_id: Snowflake,
    pub tag: Option<GuildTag>,
}

impl Serialize for GuildTagUpdate {
    fn serialize<S: Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
        serde_json::json!({
            "guild_id": self.guild_id.to_string(),
            "tag": self.tag,
        })
        .serialize(serializer)
    }
}

impl<'de> Deserialize<'de> for GuildTagUpdate {
    fn deserialize<D: Deserializer<'de>>(deserializer: D) -> Result<Self, D::Error> {
        let value = Value::deserialize(deserializer)?;
        let object = value
            .as_object()
            .ok_or_else(|| serde::de::Error::custom("GUILD_TAG_UPDATE is not an object"))?;
        let guild_id = object
            .get("guild_id")
            .cloned()
            .ok_or_else(|| serde::de::Error::custom("GUILD_TAG_UPDATE without guild_id"))
            .and_then(|id| serde_json::from_value(id).map_err(serde::de::Error::custom))?;
        Ok(GuildTagUpdate {
            guild_id,
            tag: object.get("tag").and_then(GuildTag::from_value),
        })
    }
}

/// Body of `PUT /guilds/{guild_id}/tag` (`MANAGE_GUILD`): the community's tag. `badge` and
/// `invite_code` go as `null` when unset.
#[derive(Clone, PartialEq, Eq)]
pub struct GuildTagRequest {
    pub text: String,
    pub badge: Option<TagBadge>,
    pub invite_code: Option<String>,
}

impl fmt::Debug for GuildTagRequest {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("GuildTagRequest")
            .field(
                "text",
                &format_args!("<{} chars>", self.text.chars().count()),
            )
            .field("badge", &self.badge)
            .field("invite", &self.invite_code.is_some())
            .finish()
    }
}

impl Serialize for GuildTagRequest {
    /// `{"text", "badge": {"emoji_id"} | {"emoji_name"} | null, "invite_code": string | null}`:
    /// a custom badge goes by its id alone (the server refuses both keys).
    fn serialize<S: Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
        let badge = match &self.badge {
            Some(TagBadge::Custom { id, .. }) => serde_json::json!({"emoji_id": id.to_string()}),
            Some(TagBadge::Unicode(emoji)) => serde_json::json!({"emoji_name": emoji}),
            None => Value::Null,
        };
        serde_json::json!({
            "text": self.text,
            "badge": badge,
            "invite_code": self.invite_code,
        })
        .serialize(serializer)
    }
}

/// The answer of `PUT /users/@me/guild-tag` (and `GET`): the tag the user now wears.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct WearGuildTagResponse {
    pub tag: Option<UserTag>,
}

impl<'de> Deserialize<'de> for WearGuildTagResponse {
    fn deserialize<D: Deserializer<'de>>(deserializer: D) -> Result<Self, D::Error> {
        let value = Value::deserialize(deserializer)?;
        let object = value
            .as_object()
            .ok_or_else(|| serde::de::Error::custom("not a wear answer"))?;
        Ok(WearGuildTagResponse {
            tag: object.get("tag").and_then(UserTag::from_value),
        })
    }
}

impl Serialize for WearGuildTagResponse {
    fn serialize<S: Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
        serde_json::json!({ "tag": self.tag }).serialize(serializer)
    }
}

impl<'de> Deserialize<'de> for GuildTagRequest {
    fn deserialize<D: Deserializer<'de>>(deserializer: D) -> Result<Self, D::Error> {
        let value = Value::deserialize(deserializer)?;
        let tag = GuildTag::from_value(&value)
            .ok_or_else(|| serde::de::Error::custom("not a guild tag request"))?;
        Ok(GuildTagRequest {
            text: tag.text,
            badge: tag.badge,
            invite_code: tag.invite_code,
        })
    }
}

/// Body of `PUT /users/@me/guild-tag`: the community whose tag to wear, or `null` for none.
#[derive(Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub struct WearGuildTagRequest {
    pub guild_id: Option<Snowflake>,
}

impl fmt::Debug for WearGuildTagRequest {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("WearGuildTagRequest")
            .field("wears", &self.guild_id.is_some())
            .finish()
    }
}

/// Why a tag's text is refused ([`check_tag_text`]), as the fork's `validateGuildTagText` names
/// it (`fixtures/guild_tags/text_validation.json`, `refused[].reason`).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum TagTextError {
    /// `empty`: no character.
    Empty,
    /// `too_long`: more than [`TAG_TEXT_INPUT_MAX`] UTF-16 code units as typed.
    TooLong,
    /// `invisible_or_format_character`: a control, format, private-use or default-ignorable
    /// character (zero-width characters, bidirectional controls, variation selectors, the soft
    /// hyphen, Hangul fillers).
    InvisibleOrFormat,
    /// `too_many_graphemes`: more than [`TAG_TEXT_MAX`] characters as shown.
    TooManyGraphemes,
    /// `not_letter_or_digit`: a character that does not start with a letter or a digit (a
    /// space, punctuation, a symbol, an emoji, a combining mark on its own).
    NotLetterOrDigit,
    /// `grapheme_too_long`: one character of more than [`GRAPHEME_CODE_POINTS_MAX`] code
    /// points (a letter with stacked marks).
    GraphemeTooLong,
    /// `enclosing_or_overlay_mark`: an enclosing mark (a keycap, a circle) or a combining
    /// overlay that strikes or slashes a letter ([`is_enclosing_or_overlay`]), anywhere.
    EnclosingOrOverlayMark,
    /// `too_many_marks`: one character carrying more than [`GRAPHEME_MARKS_MAX`] combining
    /// marks.
    TooManyMarks,
}

impl TagTextError {
    /// The fork's name of the reason.
    #[must_use]
    pub const fn reason(self) -> &'static str {
        match self {
            Self::Empty => "empty",
            Self::TooLong => "too_long",
            Self::InvisibleOrFormat => "invisible_or_format_character",
            Self::TooManyGraphemes => "too_many_graphemes",
            Self::NotLetterOrDigit => "not_letter_or_digit",
            Self::GraphemeTooLong => "grapheme_too_long",
            Self::EnclosingOrOverlayMark => "enclosing_or_overlay_mark",
            Self::TooManyMarks => "too_many_marks",
        }
    }
}

/// The longest text the server reads, in UTF-16 code units as sent (before NFKC).
pub const TAG_TEXT_INPUT_MAX: usize = 64;
/// The most code points one character (grapheme) of a tag has.
pub const GRAPHEME_CODE_POINTS_MAX: usize = 5;
/// The most combining marks (`Mn`, `Mc`) one character of a tag carries: three, for pointed
/// Hebrew and Tibetan stacks.
pub const GRAPHEME_MARKS_MAX: usize = 3;

/// The server's rule for a tag's text (`validateGuildTagText` of the fork,
/// `fixtures/guild_tags/README.md`), in its order, as the client can check it without
/// Unicode's tables: at most [`TAG_TEXT_INPUT_MAX`] UTF-16 units; no control, format,
/// private-use or default-ignorable character; 1 to [`TAG_TEXT_MAX`] graphemes; no enclosing
/// mark and no combining overlay anywhere; then each grapheme a letter or digit
/// (`char::is_alphanumeric`) followed by letters, digits or combining marks ([`is_mark`]), at
/// most [`GRAPHEME_CODE_POINTS_MAX`] code points and [`GRAPHEME_MARKS_MAX`] marks.
///
/// The server NFKC-normalises first and segments by Unicode's extended grapheme clusters; the
/// client has neither table, so it joins conjuncts as GB9c does ([`clusters`]), counts a
/// grapheme as NFKC would compose it
/// ([`composed_marks`]: a Latin, Greek or Cyrillic letter takes its first distinct accents
/// into one code point) and leaves the unassigned (`Cn`) check to the server. The client's
/// answer agrees with every row of the fork's table (`fixtures/guild_tags/text_validation.json`);
/// it is a hint, and the server's answer is final.
pub fn check_tag_text(text: &str) -> Result<(), TagTextError> {
    if text.encode_utf16().count() > TAG_TEXT_INPUT_MAX {
        return Err(TagTextError::TooLong);
    }
    if text.is_empty() {
        return Err(TagTextError::Empty);
    }
    if text
        .chars()
        .any(|c| c.is_control() || is_format_or_ignorable(c) || is_private_use(c))
    {
        return Err(TagTextError::InvisibleOrFormat);
    }
    let clusters = clusters(text);
    if clusters.is_empty() {
        return Err(TagTextError::Empty);
    }
    if clusters.len() > TAG_TEXT_MAX {
        return Err(TagTextError::TooManyGraphemes);
    }
    if text.chars().any(is_enclosing_or_overlay) {
        return Err(TagTextError::EnclosingOrOverlayMark);
    }
    for cluster in &clusters {
        let mut chars = cluster.chars();
        if !chars
            .next()
            .is_some_and(|first| first.is_alphanumeric() && !is_mark(first))
        {
            return Err(TagTextError::NotLetterOrDigit);
        }
        if !chars.all(|c| c.is_alphanumeric() || is_mark(c)) {
            return Err(TagTextError::NotLetterOrDigit);
        }
        let composed = composed_marks(cluster);
        if cluster.chars().count() - composed > GRAPHEME_CODE_POINTS_MAX {
            return Err(TagTextError::GraphemeTooLong);
        }
        if cluster.chars().filter(|c| is_mark(*c)).count() - composed > GRAPHEME_MARKS_MAX {
            return Err(TagTextError::TooManyMarks);
        }
    }
    Ok(())
}

/// How many of `cluster`'s marks NFKC folds into its first letter, as far as the client can
/// tell without Unicode's composition table: a Latin, Greek or Cyrillic letter followed by
/// combining diacritics (U+0300-U+036F) takes up to two of them, the leading ones while each
/// differs from those before (`e` + dot below + circumflex is `ệ`; `a` + acute + acute is `á`
/// and an acute). Errs towards fewer refusals: the server decides.
#[must_use]
pub fn composed_marks(cluster: &str) -> usize {
    let mut chars = cluster.chars();
    let Some(base) = chars.next() else {
        return 0;
    };
    if !matches!(base,
        'A'..='Z' | 'a'..='z' | '\u{00C0}'..='\u{024F}' | '\u{0370}'..='\u{04FF}'
        | '\u{1E00}'..='\u{1FFF}')
    {
        return 0;
    }
    let mut seen: Vec<char> = Vec::with_capacity(2);
    for c in chars {
        if seen.len() == 2 || !('\u{0300}'..='\u{036F}').contains(&c) || seen.contains(&c) {
            break;
        }
        seen.push(c);
    }
    seen.len()
}

/// Enclosing marks (`Me`: keycaps, circles, squares, the Cyrillic number signs) and the
/// combining overlays that strike or slash a letter (U+0334-U+0338, U+20D2-U+20F0): refused
/// anywhere in a tag's text.
#[must_use]
pub fn is_enclosing_or_overlay(c: char) -> bool {
    matches!(c,
        '\u{0334}'..='\u{0338}'
        | '\u{0488}'..='\u{0489}'
        | '\u{1ABE}'
        | '\u{20D2}'..='\u{20F0}'
        | '\u{A670}'..='\u{A672}')
}

/// `text` cut into its characters as shown: a character and the combining marks after it
/// ([`is_mark`]), and a conjunct as Unicode 15.1's rule GB9c joins it (what the server's
/// `Intl.Segmenter` does): a consonant ([`is_conjunct_consonant`]) after a virama
/// ([`is_conjunct_linker`]) of a cluster that began with a consonant stays in that cluster
/// (`क्ष`, `त्रि`). A mark with nothing before it is a character of its own. Any mark between
/// keeps the conjunct open (the rule's `Extend` is narrower), which errs towards fewer
/// characters and fewer refusals: the server decides.
#[must_use]
pub fn clusters(text: &str) -> Vec<&str> {
    let mut clusters = Vec::new();
    let mut start = None;
    // The cluster began with a consonant, and a virama since asks for the next one.
    let mut consonant = false;
    let mut linked = false;
    for (index, c) in text.char_indices() {
        if start.is_some() {
            if is_conjunct_linker(c) {
                linked |= consonant;
                continue;
            }
            if is_mark(c) {
                continue;
            }
            if linked && is_conjunct_consonant(c) {
                linked = false;
                continue;
            }
        }
        if let Some(begin) = start {
            clusters.push(&text[begin..index]);
        }
        start = Some(index);
        consonant = is_conjunct_consonant(c);
        linked = false;
    }
    if let Some(begin) = start {
        clusters.push(&text[begin..]);
    }
    clusters
}

/// The viramas that join a conjunct (`Indic_Conjunct_Break=Linker`, Unicode 17, as the
/// server's ICU has it): Devanagari, Bengali, Gujarati, Oriya, Telugu, Malayalam, Myanmar,
/// Khmer, Tai Tham, Balinese, Sundanese, Javanese, Meetei Mayek and some historic scripts.
/// Not Gurmukhi, Tamil or Kannada.
#[must_use]
pub fn is_conjunct_linker(c: char) -> bool {
    matches!(
        c,
        '\u{094D}'
            | '\u{09CD}'
            | '\u{0ACD}'
            | '\u{0B4D}'
            | '\u{0C4D}'
            | '\u{0D4D}'
            | '\u{1039}'
            | '\u{17D2}'
            | '\u{1A60}'
            | '\u{1B44}'
            | '\u{1BAB}'
            | '\u{A9C0}'
            | '\u{AAF6}'
            | '\u{10A3F}'
            | '\u{11133}'
            | '\u{113D0}'
            | '\u{1193E}'
            | '\u{11A47}'
            | '\u{11A99}'
            | '\u{11F42}'
    )
}

/// The consonants a virama joins (`Indic_Conjunct_Break=Consonant`, Unicode 17, read from the
/// server's ICU).
#[must_use]
pub fn is_conjunct_consonant(c: char) -> bool {
    matches!(c,
        '\u{0915}'..='\u{0939}' | '\u{0958}'..='\u{095F}' | '\u{0978}'..='\u{097F}'
        | '\u{0995}'..='\u{09A8}' | '\u{09AA}'..='\u{09B0}' | '\u{09B2}'
        | '\u{09B6}'..='\u{09B9}' | '\u{09DC}'..='\u{09DD}' | '\u{09DF}'
        | '\u{09F0}'..='\u{09F1}'
        | '\u{0A95}'..='\u{0AA8}' | '\u{0AAA}'..='\u{0AB0}' | '\u{0AB2}'..='\u{0AB3}'
        | '\u{0AB5}'..='\u{0AB9}' | '\u{0AF9}'
        | '\u{0B15}'..='\u{0B28}' | '\u{0B2A}'..='\u{0B30}' | '\u{0B32}'..='\u{0B33}'
        | '\u{0B35}'..='\u{0B39}' | '\u{0B5C}'..='\u{0B5D}' | '\u{0B5F}' | '\u{0B71}'
        | '\u{0C15}'..='\u{0C28}' | '\u{0C2A}'..='\u{0C39}' | '\u{0C58}'..='\u{0C5A}'
        | '\u{0D15}'..='\u{0D3A}'
        | '\u{1000}'..='\u{102A}' | '\u{103F}' | '\u{1050}'..='\u{1055}'
        | '\u{105A}'..='\u{105D}' | '\u{1061}' | '\u{1065}'..='\u{1066}'
        | '\u{106E}'..='\u{1070}' | '\u{1075}'..='\u{1081}' | '\u{108E}'
        | '\u{1780}'..='\u{17B3}'
        | '\u{1A20}'..='\u{1A54}'
        | '\u{1B0B}'..='\u{1B0C}' | '\u{1B13}'..='\u{1B33}' | '\u{1B45}'..='\u{1B4C}'
        | '\u{1B83}'..='\u{1BA0}' | '\u{1BAE}'..='\u{1BAF}' | '\u{1BBB}'..='\u{1BBD}'
        | '\u{A989}'..='\u{A98B}' | '\u{A98F}'..='\u{A9B2}' | '\u{A9E0}'..='\u{A9E4}'
        | '\u{A9E7}'..='\u{A9EF}' | '\u{A9FA}'..='\u{A9FE}'
        | '\u{AA60}'..='\u{AA6F}' | '\u{AA71}'..='\u{AA73}' | '\u{AA7A}'
        | '\u{AA7E}'..='\u{AA7F}' | '\u{AAE0}'..='\u{AAEA}' | '\u{ABC0}'..='\u{ABDA}'
        | '\u{10A00}' | '\u{10A10}'..='\u{10A13}' | '\u{10A15}'..='\u{10A17}'
        | '\u{10A19}'..='\u{10A35}'
        | '\u{11103}'..='\u{11126}' | '\u{11144}' | '\u{11147}'
        | '\u{11380}'..='\u{11389}' | '\u{1138B}' | '\u{1138E}' | '\u{11390}'..='\u{113B5}'
        | '\u{11900}'..='\u{11906}' | '\u{11909}' | '\u{1190C}'..='\u{11913}'
        | '\u{11915}'..='\u{11916}' | '\u{11918}'..='\u{1192F}'
        | '\u{11A00}' | '\u{11A0B}'..='\u{11A32}' | '\u{11A50}' | '\u{11A5C}'..='\u{11A83}'
        | '\u{11F04}'..='\u{11F10}' | '\u{11F12}'..='\u{11F33}')
}

/// Combining marks (`M*`) of the scripts tags are written in: the combining diacritics, those
/// of Cyrillic, Hebrew, Arabic and the Indic scripts, Sinhala, Thai, Lao, Tibetan (its
/// subjoined letters), Khmer, the Kana voicing marks and the combining half marks. Variation selectors are default-ignorable, not marks here.
#[must_use]
pub fn is_mark(c: char) -> bool {
    matches!(c,
        '\u{0300}'..='\u{036F}'
        | '\u{0483}'..='\u{0489}'
        | '\u{0591}'..='\u{05BD}'
        | '\u{05BF}'
        | '\u{05C1}'..='\u{05C2}'
        | '\u{05C4}'..='\u{05C5}'
        | '\u{05C7}'
        | '\u{0610}'..='\u{061A}'
        | '\u{064B}'..='\u{065F}'
        | '\u{0670}'
        | '\u{06D6}'..='\u{06DC}'
        | '\u{06DF}'..='\u{06E4}'
        | '\u{06E7}'..='\u{06E8}'
        | '\u{06EA}'..='\u{06ED}'
        | '\u{0900}'..='\u{0903}'
        | '\u{093A}'..='\u{093C}'
        | '\u{093E}'..='\u{094F}'
        | '\u{0951}'..='\u{0957}'
        | '\u{0962}'..='\u{0963}'
        | '\u{0981}'..='\u{0983}'
        | '\u{09BC}'
        | '\u{09BE}'..='\u{09CD}'
        | '\u{09D7}'
        | '\u{0A01}'..='\u{0A03}'
        | '\u{0A3C}'..='\u{0A51}'
        | '\u{0A81}'..='\u{0A83}'
        | '\u{0ABC}'
        | '\u{0ABE}'..='\u{0ACD}'
        | '\u{0B01}'..='\u{0B03}'
        | '\u{0B3C}'
        | '\u{0B3E}'..='\u{0B57}'
        | '\u{0B82}'
        | '\u{0BBE}'..='\u{0BCD}'
        | '\u{0BD7}'
        | '\u{0C00}'..='\u{0C04}'
        | '\u{0C3E}'..='\u{0C56}'
        | '\u{0C81}'..='\u{0C83}'
        | '\u{0CBC}'
        | '\u{0CBE}'..='\u{0CD6}'
        | '\u{0D00}'..='\u{0D03}'
        | '\u{0D3B}'..='\u{0D3C}'
        | '\u{0D3E}'..='\u{0D4D}'
        | '\u{0D57}'
        | '\u{0DCA}'..='\u{0DDF}'
        | '\u{0E31}'
        | '\u{0E34}'..='\u{0E3A}'
        | '\u{0E47}'..='\u{0E4E}'
        | '\u{0EB1}'
        | '\u{0EB4}'..='\u{0EBC}'
        | '\u{0EC8}'..='\u{0ECE}'
        | '\u{0F18}'..='\u{0F19}'
        | '\u{0F35}'
        | '\u{0F37}'
        | '\u{0F39}'
        | '\u{0F3E}'..='\u{0F3F}'
        | '\u{0F71}'..='\u{0F84}'
        | '\u{0F86}'..='\u{0F87}'
        | '\u{0F8D}'..='\u{0FBC}'
        | '\u{0FC6}'
        | '\u{17B6}'..='\u{17D3}'
        | '\u{1AB0}'..='\u{1AFF}'
        | '\u{1DC0}'..='\u{1DFF}'
        | '\u{20D0}'..='\u{20FF}'
        | '\u{302A}'..='\u{302F}'
        | '\u{3099}'..='\u{309A}'
        | '\u{FE20}'..='\u{FE2F}')
}

/// Format (`Cf`) and default-ignorable code points: invisible, or turning text around.
#[must_use]
pub fn is_format_or_ignorable(c: char) -> bool {
    matches!(c,
        '\u{00AD}'
        | '\u{034F}'
        | '\u{0600}'..='\u{0605}'
        | '\u{061C}'
        | '\u{06DD}'
        | '\u{070F}'
        | '\u{115F}'..='\u{1160}'
        | '\u{17B4}'..='\u{17B5}'
        | '\u{180B}'..='\u{180F}'
        | '\u{200B}'..='\u{200F}'
        | '\u{202A}'..='\u{202E}'
        | '\u{2060}'..='\u{206F}'
        | '\u{3164}'
        | '\u{FE00}'..='\u{FE0F}'
        | '\u{FEFF}'
        | '\u{FFA0}'
        | '\u{FFF0}'..='\u{FFFB}'
        | '\u{1BCA0}'..='\u{1BCA3}'
        | '\u{1D173}'..='\u{1D17A}'
        | '\u{E0000}'..='\u{E0FFF}')
}

fn is_private_use(c: char) -> bool {
    matches!(c, '\u{E000}'..='\u{F8FF}' | '\u{F0000}'..='\u{FFFFD}' | '\u{100000}'..='\u{10FFFD}')
}
