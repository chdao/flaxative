//! Editing one's own profile (Profile spec §5; plan Task 4): the profile members of
//! `PATCH /users/@me`, answered as the fork's API does (as of the fork's `main` at
//! `ba98441b4`):
//!
//! - the schema (`packages/schema/src/domains/user/UserRequestSchemas.ts:63-129`,
//!   `primitives/UserValidators.ts:77-114`, `primitives/SchemaPrimitives.ts:157-183`,
//!   `primitives/FileValidators.ts:81-113`): every member optional, absent is unchanged and
//!   `null` removes (not for `username`); texts are trimmed of control characters and spaces
//!   and counted in UTF-16 units; `global_name` 1–32, not `everyone`/`here`, not containing
//!   `system message`; `pronouns` 1–40; `bio` 1–320; `accent_color` 0 to `0xffffff`;
//!   `username` 1–32 of `[a-zA-Z0-9_]`, not `everyone`/`here`, not containing `fluxer` or
//!   `system message`; `avatar` and `banner` base64, bare or as a `data:` URI (an empty one
//!   is `BASE64_LENGTH_INVALID`);
//! - the username (`api/user/services/UserAccountSecurityService.ts:80-180`,
//!   `api/user/FluxerTagChangeRateLimit.ts`): a different name asks for the identity check
//!   (`sudo.rs`); a change counts against `username_changes_allowed` per three hours; a name
//!   held by another account (one of the fixtures' users, or `taken_usernames`; any case) is
//!   `USERNAME_ALREADY_TAKEN`;
//! - the profile (`api/user/services/UserAccountProfileService.ts:60-360`): a changed bio,
//!   pronouns or accent colour counts against 25 per thirty minutes; a bio longer than the
//!   account's `max_bio_length` (`bio_max`) is `CONTENT_EXCEEDS_MAX_LENGTH`; then the bio's
//!   custom emoji are rewritten as `sanitizeCustomEmojis` does without a guild
//!   (`:151-162`, `api/utils/EmojiUtils.ts:43-74, 76-91, 194-198`): outside code fences and
//!   inline code, `<:name:id>` and `<a:name:id>` become `:name:` when no community of the
//!   scenario has the emoji or the account lacks `feature_global_expressions`
//!   (`[profile] global_expressions`); an avatar counts against `avatar_changes_allowed`
//!   per thirty minutes, a banner against 25; any banner
//!   without the `banner` grant is `BANNERS_REQUIRE_PREMIUM`; a picture over `avatar_max_size`
//!   is `IMAGE_SIZE_EXCEEDS_LIMIT`, one the `image` crate cannot read (SVG aside) is
//!   `INVALID_IMAGE_FORMAT`, a GIF avatar without `animated_avatar` is
//!   `ANIMATED_AVATARS_REQUIRE_PREMIUM`. A picture's hash is the shared image helper's
//!   (`admin.rs`), with `a_` when the bytes are a GIF (the server identifies the bytes and
//!   ignores the URI's type). Removing the avatar clears `avatar_color`, removing the banner
//!   `banner_color`;
//! - the events (`api/user/services/PartialUserChangePropagation.ts`): `USER_UPDATE` with the
//!   private user when something changed; when the username, display name or avatar changed,
//!   `GUILD_MEMBER_UPDATE` in every community the user is in, with the member and its full
//!   user.
//!
//! Nothing is applied unless the whole request passes. Stored values and pictures last until
//! the server stops; `GET /users/@me`, `GET /users/{id}/profile` and the media routes
//! (`avatars/{user}/{hash}.webp`, `banners/{user}/{hash}.webp`) reflect them, the pictures
//! served as uploaded (the real proxy converts them to WebP).
//!
//! Differences, deliberate: the hash is not the first eight hex digits of an MD5 (no hashing
//! crate for it here; a hash is opaque to the client); the avatar colour is not derived from
//! a new avatar; formats are those the `image` crate reads, plus SVG; the content blocklist
//! and `PRESENCE_UPDATE` to friends are not served. Rate-limit counts are taken when a change
//! is applied, not when it is attempted.
//!
//! No value, picture or path is logged; `Debug` of the stored state shows counts only.

use std::collections::{BTreeMap, HashMap};
use std::fmt;
use std::time::{Duration, Instant};

use fluxer_proto::Snowflake;
use fluxer_proto::limits::{FEATURE_ANIMATED_AVATAR, FEATURE_ANIMATED_BANNER, MAX_BIO_LENGTH};
use image::ImageFormat;
use serde::Deserialize;
use serde_json::{Map, Value, json};

use crate::admin::image;
use crate::chat::{Refused, partial_user, snowflake};
use crate::images::{AssetPath, Kind};
use crate::scenario::{Mutable, World};

/// The server's default `avatar_max_size` (`AVATAR_MAX_SIZE`, `LimitConstants.ts`): 10 MiB.
const AVATAR_MAX_SIZE: u64 = 10 * 1024 * 1024;
/// The limit that lets an account use every community's expressions everywhere
/// (`checkUserGlobalExpressions`, `EmojiUtils.ts:111-119`).
const FEATURE_GLOBAL_EXPRESSIONS: &str = "feature_global_expressions";
/// `MAX_BIO_LENGTH` (`LimitConstants.ts`).
const MAX_BIO: usize = 320;
/// `BASE64_IMAGE_MAX_SIZE` (`LimitConstants.ts`: 100 MiB) as base64 characters
/// (`base64LengthForBytes`).
const BASE64_IMAGE_MAX_LENGTH: u64 = 4 * (100 * 1024 * 1024_u64).div_ceil(3);
/// Changes of the bio, pronouns, accent colour or banner in [`PROFILE_WINDOW`].
pub(crate) const PROFILE_CHANGES: usize = 25;
pub(crate) const PROFILE_WINDOW: Duration = Duration::from_secs(30 * 60);
/// `FluxerTagChangeRateLimit.ts`: 5 username changes per three hours.
const USERNAME_CHANGES: usize = 5;
const USERNAME_WINDOW: Duration = Duration::from_secs(3 * 60 * 60);

/// The members of the private user that others see (`hasPartialUserFieldsChanged`).
const PUBLIC_MEMBERS: [&str; 4] = ["username", "global_name", "avatar", "avatar_color"];
/// The members of the private user that `GET /users/{id}/profile` has in `user_profile`.
const PROFILE_MEMBERS: [&str; 5] = ["bio", "pronouns", "banner", "banner_color", "accent_color"];
/// The members a remote step may set.
const REMOTE_MEMBERS: [&str; 9] = [
    "username",
    "global_name",
    "avatar",
    "avatar_color",
    "bio",
    "pronouns",
    "banner",
    "banner_color",
    "accent_color",
];

const INVALID_FORMAT: &str = "The provided value is in an invalid format.";
/// The extensions `INVALID_IMAGE_FORMAT` names for avatars and banners
/// (`fixtures/errors/profile_invalid_image.json`).
const IMAGE_EXTENSIONS: &str = "png, jpeg, webp, gif, apng, avif, heic, heif, jxl, svg";

/// `[profile]` of a scenario: what the account may do, and the remote steps.
#[derive(Clone, Debug, Deserialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct ProfileConfig {
    /// `feature_animated_avatar`: GIF avatars are accepted.
    #[serde(default)]
    pub(crate) animated_avatar: bool,
    /// `feature_animated_banner`: a banner is accepted at all.
    #[serde(default)]
    pub(crate) banner: bool,
    /// `avatar_max_size`, in bytes, for avatars and banners.
    #[serde(default = "default_avatar_max_size")]
    pub(crate) avatar_max_size: u64,
    /// `max_bio_length`, in UTF-16 units.
    #[serde(default = "default_bio_max")]
    pub(crate) bio_max: usize,
    /// `feature_global_expressions`: a custom emoji of any community stays in the bio (the
    /// server's default is 0: every custom emoji of the bio becomes `:name:`).
    #[serde(default)]
    pub(crate) global_expressions: bool,
    /// Usernames another account holds, beside those of the fixtures' users.
    #[serde(default)]
    pub(crate) taken_usernames: Vec<String>,
    /// Username changes per three hours.
    #[serde(default = "default_username_changes")]
    pub(crate) username_changes_allowed: usize,
    /// Avatar changes per thirty minutes.
    #[serde(default = "default_avatar_changes")]
    pub(crate) avatar_changes_allowed: usize,
    /// Steps fired by name: another device or another member changes a profile.
    #[serde(default)]
    pub(crate) remote: Vec<RemoteStep>,
    /// The instance has no tags (discovery's `features.tag_style` is `none`): the client
    /// offers "Change username" (Profile spec §6.4).
    #[serde(default)]
    pub(crate) unique_usernames: bool,
}

fn default_avatar_max_size() -> u64 {
    AVATAR_MAX_SIZE
}

fn default_bio_max() -> usize {
    MAX_BIO
}

fn default_username_changes() -> usize {
    USERNAME_CHANGES
}

fn default_avatar_changes() -> usize {
    PROFILE_CHANGES
}

impl Default for ProfileConfig {
    fn default() -> Self {
        Self {
            animated_avatar: false,
            banner: false,
            avatar_max_size: AVATAR_MAX_SIZE,
            bio_max: MAX_BIO,
            global_expressions: false,
            taken_usernames: Vec::new(),
            username_changes_allowed: USERNAME_CHANGES,
            avatar_changes_allowed: PROFILE_CHANGES,
            remote: Vec::new(),
            unique_usernames: false,
        }
    }
}

impl ProfileConfig {
    /// Why the config cannot be served: a remote step setting a member it may not.
    pub(crate) fn check(&self) -> Result<(), String> {
        for step in &self.remote {
            if let Some(key) = step
                .set
                .keys()
                .chain(&step.clear)
                .find(|key| !REMOTE_MEMBERS.contains(&key.as_str()))
            {
                return Err(format!(
                    "profile step {} changes {key}, which a step cannot change",
                    step.name
                ));
            }
        }
        Ok(())
    }
}

/// `[[profile.remote]]`: a change of a profile made elsewhere. Without `user_id` (or with the
/// user's own), the account's other session saved its profile; otherwise another member
/// changed theirs. Pictures are given as hashes.
#[derive(Clone, Debug, Deserialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct RemoteStep {
    pub(crate) name: String,
    #[serde(default)]
    pub(crate) user_id: Option<Snowflake>,
    /// Members and their new values.
    #[serde(default)]
    pub(crate) set: BTreeMap<String, toml::Value>,
    /// Members set to `null`.
    #[serde(default)]
    pub(crate) clear: Vec<String>,
}

/// Why a profile step could not be played.
#[derive(Debug, thiserror::Error)]
pub enum ProfileScriptError {
    /// The scenario has no `[[profile.remote]]` step of that name.
    #[error("the scenario has no profile step called {0:?}")]
    UnknownStep(String),
}

/// A picture as uploaded.
#[derive(Clone)]
pub(crate) struct Picture {
    pub(crate) content_type: String,
    pub(crate) bytes: Vec<u8>,
}

/// What changed while the server runs.
#[derive(Default)]
pub(crate) struct ProfileState {
    /// Members of the private user set since the server started.
    own: Map<String, Value>,
    /// Members of other users' partial users set by remote steps.
    others: HashMap<Snowflake, Map<String, Value>>,
    /// Uploaded pictures by kind and hash (the user's own only).
    pictures: HashMap<(PictureKind, String), Picture>,
    /// When each counted change was made, by counter.
    changes: HashMap<Counter, Vec<Instant>>,
}

impl fmt::Debug for ProfileState {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        // Counts only: the values are the user's profile.
        f.debug_struct("ProfileState")
            .field("own", &self.own.len())
            .field("others", &self.others.len())
            .field("pictures", &self.pictures.len())
            .finish_non_exhaustive()
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub(crate) enum PictureKind {
    Avatar,
    Banner,
}

/// The rate limits of the profile.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub(crate) enum Counter {
    Username,
    Avatar,
    Banner,
    Bio,
    Pronouns,
    AccentColor,
}

impl Counter {
    fn path(self) -> &'static str {
        match self {
            Self::Username => "username",
            Self::Avatar => "avatar",
            Self::Banner => "banner",
            Self::Bio => "bio",
            Self::Pronouns => "pronouns",
            Self::AccentColor => "accent_color",
        }
    }

    fn code(self) -> &'static str {
        match self {
            Self::Username => "USERNAME_CHANGED_TOO_MANY_TIMES",
            Self::Avatar => "AVATAR_CHANGED_TOO_MANY_TIMES",
            Self::Banner => "BANNER_CHANGED_TOO_MANY_TIMES",
            Self::Bio => "BIO_CHANGED_TOO_MANY_TIMES",
            Self::Pronouns => "PRONOUNS_CHANGED_TOO_MANY_TIMES",
            Self::AccentColor => "ACCENT_COLOR_CHANGED_TOO_MANY_TIMES",
        }
    }

    /// What the message calls the field (`rate_limits.*_changed_too_often`).
    fn noun(self) -> &'static str {
        match self {
            Self::Username => "username",
            Self::Avatar => "avatar",
            Self::Banner => "banner",
            Self::Bio => "bio",
            Self::Pronouns => "pronouns",
            Self::AccentColor => "accent color",
        }
    }

    fn window(self) -> Duration {
        match self {
            Self::Username => USERNAME_WINDOW,
            _ => PROFILE_WINDOW,
        }
    }

    fn allowed(self, config: &ProfileConfig) -> usize {
        match self {
            Self::Username => config.username_changes_allowed,
            Self::Avatar => config.avatar_changes_allowed,
            _ => PROFILE_CHANGES,
        }
    }
}

/// A validated request: the members to set and what to count, applied together.
#[derive(Default)]
struct Change {
    set: Vec<(&'static str, Value)>,
    pictures: Vec<(PictureKind, String, Picture)>,
    counted: Vec<Counter>,
}

/// The parsed members of the request, in the schema's order.
#[derive(Default)]
struct Members {
    username: Option<String>,
    global_name: Option<Option<String>>,
    avatar: Option<Option<Upload>>,
    banner: Option<Option<Upload>>,
    bio: Option<Option<String>>,
    pronouns: Option<Option<String>>,
    accent_color: Option<Option<u32>>,
    /// Profile local time (#1094): an IANA identifier, or `null`.
    timezone: Option<Option<String>>,
    timezone_privacy_flags: Option<u32>,
    /// The tag sent with a username change on an instance with tags (#1093).
    discriminator: Option<String>,
}

/// A picture of the request, decoded.
pub(crate) struct Upload {
    pub(crate) hash: String,
    pub(crate) animated: bool,
    /// Whether the `image` crate read it, or it is an SVG.
    pub(crate) readable: bool,
    pub(crate) picture: Picture,
}

/// Adds the `[profile]` grants to the limit document's `default` rule, so that what the client
/// resolves agrees with what this server accepts.
pub(crate) fn announce_limits(well_known: &mut Value, config: &ProfileConfig) {
    let Some(overrides) = default_overrides(well_known) else {
        return;
    };
    overrides[FEATURE_ANIMATED_AVATAR] = json!(u8::from(config.animated_avatar));
    overrides[FEATURE_ANIMATED_BANNER] = json!(u8::from(config.banner));
    overrides[MAX_BIO_LENGTH] = json!(config.bio_max);
    overrides[FEATURE_GLOBAL_EXPRESSIONS] = json!(u8::from(config.global_expressions));
    overrides["avatar_max_size"] = json!(config.avatar_max_size);
    if config.unique_usernames {
        well_known["features"]["tag_style"] = json!("none");
    }
}

/// The `overrides` of the limit document's `default` rule, made when missing.
pub(crate) fn default_overrides(well_known: &mut Value) -> Option<&mut Value> {
    let limits = &mut well_known["limits"];
    if !limits["rules"].is_array() {
        limits["rules"] = json!([]);
    }
    let rules = limits["rules"].as_array_mut()?;
    let index = match rules.iter().position(|rule| rule["id"] == "default") {
        Some(index) => index,
        None => {
            rules.push(json!({"id": "default", "overrides": {}}));
            rules.len() - 1
        }
    };
    Some(&mut rules[index]["overrides"])
}

// ---- the schema ------------------------------------------------------------------------------

pub(crate) fn invalid_format(path: &'static str) -> Refused {
    Refused::form_message(path, "INVALID_FORMAT", INVALID_FORMAT)
}

/// `normalizeString`: control and format characters removed, then trimmed.
pub(crate) fn normalize(text: &str) -> String {
    text.chars()
        .filter(|c| !is_removed(*c))
        .collect::<String>()
        .trim()
        .to_owned()
}

fn is_removed(c: char) -> bool {
    matches!(c,
        '\u{0}'..='\u{8}' | '\u{b}' | '\u{c}' | '\u{e}'..='\u{1f}' | '\u{7f}'..='\u{9f}'
        | '\u{ad}' | '\u{200b}'..='\u{200f}' | '\u{202a}'..='\u{202e}' | '\u{2060}'..='\u{2064}'
        | '\u{2066}'..='\u{2069}' | '\u{feff}')
}

/// JavaScript's `length`.
fn utf16_len(text: &str) -> usize {
    text.encode_utf16().count()
}

/// A nullable string: `None` for `null`, else the normalized text.
fn nullable_text(path: &'static str, value: &Value) -> Result<Option<String>, Refused> {
    match value {
        Value::Null => Ok(None),
        Value::String(text) => Ok(Some(normalize(text))),
        _ => Err(invalid_format(path)),
    }
}

/// `createStringType(1, max)`.
pub(crate) fn bounded_text(
    path: &'static str,
    value: &Value,
    max: usize,
) -> Result<Option<String>, Refused> {
    let text = nullable_text(path, value)?;
    if let Some(text) = &text
        && !(1..=max).contains(&utf16_len(text))
    {
        return Err(Refused::form_message(
            path,
            "STRING_LENGTH_INVALID",
            &format!("String length must be between 1 and {max} characters."),
        ));
    }
    Ok(text)
}

/// `GlobalNameType.nullish()`.
fn global_name(value: &Value) -> Result<Option<String>, Refused> {
    const PATH: &str = "global_name";
    let Some(name) = nullable_text(PATH, value)? else {
        return Ok(None);
    };
    if !(1..=fluxer_proto::GLOBAL_NAME_MAX).contains(&utf16_len(&name)) {
        return Err(Refused::form_message(
            PATH,
            "GLOBAL_NAME_LENGTH_INVALID",
            "Global name must be between 1 and 32 characters.",
        ));
    }
    let lower = name.to_lowercase();
    if lower == "everyone" || lower == "here" {
        return Err(Refused::form_message(
            PATH,
            "GLOBAL_NAME_RESERVED_VALUE",
            "Global name can't be \"everyone\" or \"here\".",
        ));
    }
    if lower.contains("system message") {
        return Err(Refused::form_message(
            PATH,
            "GLOBAL_NAME_CANNOT_CONTAIN_RESERVED_TERMS",
            "Display name can't contain \"system message\".",
        ));
    }
    Ok(Some(name))
}

/// `UsernameType`: never `null`.
fn username(value: &Value) -> Result<String, Refused> {
    const PATH: &str = "username";
    let Value::String(raw) = value else {
        return Err(invalid_format(PATH));
    };
    let name = raw.trim();
    if !(1..=fluxer_proto::USERNAME_MAX).contains(&utf16_len(name)) {
        return Err(Refused::form_message(
            PATH,
            "USERNAME_LENGTH_INVALID",
            "Username must be between 1 and 32 characters.",
        ));
    }
    if !name.bytes().all(|b| b.is_ascii_alphanumeric() || b == b'_') {
        return Err(Refused::form_message(
            PATH,
            "USERNAME_INVALID_CHARACTERS",
            "Username can only contain Latin letters (a-z, A-Z), numbers (0-9), and underscores (_).",
        ));
    }
    let lower = name.to_ascii_lowercase();
    if lower == "everyone" || lower == "here" {
        return Err(Refused::form_message(
            PATH,
            "USERNAME_RESERVED_VALUE",
            "Username can't be \"everyone\" or \"here\".",
        ));
    }
    if lower.contains("fluxer") || lower.contains("system message") {
        return Err(Refused::form_message(
            PATH,
            "USERNAME_CANNOT_CONTAIN_RESERVED_TERMS",
            "Username can't contain \"fluxer\" or \"system message\".",
        ));
    }
    Ok(name.to_owned())
}

/// `ColorType.nullish()`.
/// `timezone`: `null`, or what looks like an IANA identifier (`Area/City` or `UTC`, at most
/// 64 characters; the real server checks it against its time zone list).
fn timezone(value: &Value) -> Result<Option<String>, Refused> {
    const PATH: &str = "timezone";
    match value {
        Value::Null => Ok(None),
        Value::String(zone)
            if !zone.is_empty()
                && zone.len() <= 64
                && (zone.contains('/') || zone == "UTC")
                && zone
                    .chars()
                    .all(|c| c.is_ascii_alphanumeric() || "/_+-".contains(c)) =>
        {
            Ok(Some(zone.clone()))
        }
        _ => Err(invalid_format(PATH)),
    }
}

pub(crate) fn accent_color(value: &Value) -> Result<Option<u32>, Refused> {
    const PATH: &str = "accent_color";
    if value.is_null() {
        return Ok(None);
    }
    let number = value.as_i64().ok_or_else(|| invalid_format(PATH))?;
    if number < 0 {
        return Err(Refused::form_message(
            PATH,
            "COLOR_VALUE_TOO_LOW",
            "Color value must be at least 0x000000.",
        ));
    }
    u32::try_from(number)
        .ok()
        .filter(|color| *color <= 0x00ff_ffff)
        .map(Some)
        .ok_or_else(|| {
            Refused::form_message(
                PATH,
                "COLOR_VALUE_TOO_HIGH",
                "Color value must not exceed 0xffffff.",
            )
        })
}

/// `createBase64ImageType().nullish()`, decoded with the shared helper; the format is read
/// from the bytes.
pub(crate) fn upload(path: &'static str, value: &Value) -> Result<Option<Upload>, Refused> {
    match value {
        Value::String(raw) if normalize(raw).is_empty() => {
            return Err(Refused::form_message(
                path,
                "BASE64_LENGTH_INVALID",
                &format!(
                    "Base64 string length must be between 1 and {BASE64_IMAGE_MAX_LENGTH} characters."
                ),
            ));
        }
        Value::String(_) | Value::Null => {}
        _ => return Err(invalid_format(path)),
    }
    let Some(decoded) = image(path, value).map_err(|_| invalid_image(path))? else {
        return Ok(None);
    };
    let format = image::guess_format(&decoded.bytes).ok();
    let svg = decoded.mime == "image/svg+xml" || looks_like_svg(&decoded.bytes);
    let animated = format == Some(ImageFormat::Gif);
    let digest = decoded
        .hash
        .strip_prefix("a_")
        .unwrap_or(&decoded.hash)
        .to_owned();
    let content_type = match format {
        Some(format) => format.to_mime_type().to_owned(),
        None if svg => "image/svg+xml".to_owned(),
        None => decoded.mime.clone(),
    };
    Ok(Some(Upload {
        hash: if animated {
            format!("a_{digest}")
        } else {
            digest
        },
        animated,
        readable: decoded.size.is_some() || svg,
        picture: Picture {
            content_type,
            bytes: decoded.bytes,
        },
    }))
}

fn looks_like_svg(bytes: &[u8]) -> bool {
    let head = &bytes[..bytes.len().min(256)];
    let text = String::from_utf8_lossy(head);
    let text = text.trim_start();
    text.starts_with("<svg") || (text.starts_with("<?xml") && text.contains("<svg"))
}

fn invalid_image(path: &'static str) -> Refused {
    Refused::form_message(
        path,
        "INVALID_IMAGE_FORMAT",
        &format!("Invalid image format. Supported extensions: {IMAGE_EXTENSIONS}."),
    )
}

impl Members {
    /// The schema, in the order of `UserUpdateRequest`'s members.
    fn parse(fields: &Map<String, Value>) -> Result<Self, Refused> {
        let mut members = Self::default();
        if let Some(value) = fields.get("username") {
            members.username = Some(username(value)?);
        }
        if let Some(value) = fields.get("global_name") {
            members.global_name = Some(global_name(value)?);
        }
        if let Some(value) = fields.get("avatar") {
            members.avatar = Some(upload("avatar", value)?);
        }
        if let Some(value) = fields.get("banner") {
            members.banner = Some(upload("banner", value)?);
        }
        if let Some(value) = fields.get("bio") {
            members.bio = Some(bounded_text("bio", value, fluxer_proto::BIO_MAX)?);
        }
        if let Some(value) = fields.get("pronouns") {
            members.pronouns = Some(bounded_text("pronouns", value, fluxer_proto::PRONOUNS_MAX)?);
        }
        if let Some(value) = fields.get("accent_color") {
            members.accent_color = Some(accent_color(value)?);
        }
        if let Some(value) = fields.get("discriminator") {
            members.discriminator = Some(
                value
                    .as_str()
                    .filter(|tag| tag.len() == 4 && tag.chars().all(|c| c.is_ascii_digit()))
                    .map(str::to_owned)
                    .ok_or_else(|| invalid_format("discriminator"))?,
            );
        }
        if let Some(value) = fields.get("timezone") {
            members.timezone = Some(timezone(value)?);
        }
        if let Some(value) = fields.get("timezone_privacy_flags") {
            members.timezone_privacy_flags = Some(
                value
                    .as_u64()
                    .and_then(|flags| u32::try_from(flags).ok())
                    .filter(|flags| *flags <= 0b111)
                    .ok_or_else(|| invalid_format("timezone_privacy_flags"))?,
            );
        }
        Ok(members)
    }
}

// ---- the bio's custom emoji -------------------------------------------------------------------

/// `sanitizeCustomEmojis` with no guild (`fluxer_api/src/api/utils/EmojiUtils.ts:43-74`, the
/// branch without a guild `:194-198`), as `processBioUpdate` calls it for the global bio
/// (`api/user/services/UserAccountProfileService.ts:151-162`).
pub(crate) fn rewrite_bio_emoji(
    bio: &str,
    known: &dyn Fn(u64) -> bool,
    global_expressions: bool,
) -> String {
    let escaped = escaped_contexts(bio);
    let mut out = String::with_capacity(bio.len());
    let mut copied = 0;
    let mut from = 0;
    // `CUSTOM_EMOJI_MARKDOWN_REGEX` (`:16`) run with `exec` from left to right; a match that
    // starts in code is skipped whole (`collectEmojiMatches`, `:93-109`).
    while let Some(found) = bio[from..].find('<') {
        let start = from + found;
        let Some((end, name, id)) = custom_emoji_at(bio, start) else {
            from = start + 1;
            continue;
        };
        from = end;
        if escaped.iter().any(|range| range.contains(&start)) {
            continue;
        }
        // `shouldReplaceEmoji` without a guild (`:194-198`): an emoji no community has (an id
        // past 64 bits is none), or any emoji for an account without the grant.
        let exists = id.parse::<u64>().is_ok_and(known);
        if !exists || !global_expressions {
            out.push_str(&bio[copied..start]);
            out.push(':');
            out.push_str(name);
            out.push(':');
            copied = end;
        }
    }
    out.push_str(&bio[copied..]);
    out
}

/// `/<(a)?:([^:]+):(\d+)>/` at `start` (a `<`): the end of the match, the name and the id.
/// Nothing in the pattern can backtrack into another split: the name runs to the next `:`, the
/// id is ASCII digits up to the `>`.
fn custom_emoji_at(text: &str, start: usize) -> Option<(usize, &str, &str)> {
    let rest = text.get(start + 1..)?;
    let rest = rest.strip_prefix('a').unwrap_or(rest);
    let rest = rest.strip_prefix(':')?;
    let colon = rest.find(':')?;
    let (name, rest) = (&rest[..colon], &rest[colon + 1..]);
    if name.is_empty() {
        return None;
    }
    let digits = rest.bytes().take_while(u8::is_ascii_digit).count();
    if digits == 0 || rest.as_bytes().get(digits) != Some(&b'>') {
        return None;
    }
    let id = &rest[..digits];
    let end = text.len() - rest.len() + digits + 1;
    Some((end, name, id))
}

/// `parseEscapedContexts` (`EmojiUtils.ts:76-91`): the code fences (```` /```[\s\S]*?```/g ````),
/// then the inline code spans (`` /`[^`]+`/g ``) that do not start inside a fence, as byte
/// ranges.
fn escaped_contexts(text: &str) -> Vec<std::ops::Range<usize>> {
    let mut contexts = Vec::new();
    let mut from = 0;
    while let Some(open) = text[from..].find("```").map(|at| from + at) {
        // No closing fence after this one means none after any later one either.
        let Some(close) = text[open + 3..].find("```").map(|at| open + 3 + at) else {
            break;
        };
        contexts.push(open..close + 3);
        from = close + 3;
    }
    let fences = contexts.len();
    let mut from = 0;
    while let Some(open) = text[from..].find('`').map(|at| from + at) {
        let after = open + 1;
        // `[^`]+` needs a character that is not a backtick, then the closing one.
        if text.as_bytes().get(after).is_none_or(|byte| *byte == b'`') {
            from = after;
            continue;
        }
        let Some(close) = text[after..].find('`').map(|at| after + at) else {
            break;
        };
        if !contexts[..fences].iter().any(|fence| fence.contains(&open)) {
            contexts.push(open..close + 1);
        }
        from = close + 1;
    }
    contexts
}

// ---- the services ----------------------------------------------------------------------------

pub(crate) fn rate_limited(counter: Counter, wait: Duration) -> Refused {
    let minutes = wait.as_secs().div_ceil(60).max(1);
    let unit = if minutes == 1 { "minute" } else { "minutes" };
    Refused::form_message(
        counter.path(),
        counter.code(),
        &format!(
            "You've changed your {} too often recently. Please try again in {minutes} {unit}.",
            counter.noun()
        ),
    )
}

impl ProfileState {
    /// Sets on a private user (`GET /users/@me`'s, `READY`'s) the members saved since the
    /// server started.
    pub(crate) fn overlay_user(&self, user: &mut Value) {
        if let Some(fields) = user.as_object_mut() {
            for (key, value) in &self.own {
                fields.insert(key.clone(), value.clone());
            }
        }
    }

    /// The refusal when `counter` has no change left in its window.
    fn check(&mut self, counter: Counter, config: &ProfileConfig) -> Result<(), Refused> {
        let now = Instant::now();
        let window = counter.window();
        let made = self.changes.entry(counter).or_default();
        made.retain(|at| now.duration_since(*at) < window);
        if made.len() < counter.allowed(config) {
            return Ok(());
        }
        let wait = made.first().map_or(window, |oldest| {
            window.saturating_sub(now.duration_since(*oldest))
        });
        Err(rate_limited(counter, wait))
    }
}

impl World {
    /// The current value of a member of the private user: as changed, else as in `READY`, else
    /// (for the profile members `READY` lacks) as in the user's profile fixture.
    fn own_value(&self, mutable: &Mutable, key: &str) -> Value {
        if let Some(value) = mutable.profile.own.get(key) {
            return value.clone();
        }
        if let Some(value) = self.me.get(key) {
            return value.clone();
        }
        if PROFILE_MEMBERS.contains(&key)
            && let Some(profile) = self.fixture_profile(self.me_id)
        {
            return profile["user_profile"][key].clone();
        }
        Value::Null
    }

    /// The private user as it is now: `READY`'s with the changes made since.
    pub(crate) fn user_now(&self, mutable: &Mutable) -> Value {
        let mut user = self.me.clone();
        crate::shell::overlay_user(&mut user, mutable.mention_flags);
        mutable.profile.overlay_user(&mut user);
        // Two-factor, the password's date and voice activity (`account.rs`, `settings.rs`).
        mutable.account.overlay_user(&mut user);
        user
    }

    /// Validates the profile members of a `PATCH /users/@me` and answers the identity check
    /// when the username changes: what to apply, and the check's token. Nothing is applied.
    fn profile_change(
        &self,
        mutable: &mut Mutable,
        fields: &Map<String, Value>,
        body: &Value,
        token: Option<&str>,
    ) -> Result<(Change, Option<String>), Refused> {
        let members = Members::parse(fields)?;
        let config = &self.profile_config;
        let current = |mutable: &Mutable, key| self.own_value(mutable, key);
        let mut change = Change::default();

        // `UserAccountSecurityService`: the identity check, then the username.
        let mut answered = None;
        let new_name = members.username.clone();
        if let Some(name) = members.username {
            let old = current(mutable, "username");
            let old = old.as_str().unwrap_or_default().to_owned();
            if name != old {
                answered = Some(mutable.admin.sudo.verify(token, body)?);
                mutable.profile.check(Counter::Username, config)?;
                change.counted.push(Counter::Username);
                if !name.eq_ignore_ascii_case(&old) && self.username_taken(&name) {
                    return Err(Refused::form_message(
                        "username",
                        "USERNAME_ALREADY_TAKEN",
                        "This username is already taken.",
                    ));
                }
                change.set.push(("username", json!(name)));
            }
        }
        // The tag of a username change on an instance with tags (#1093): kept when no one
        // else has the name with it, else rerolled to the first free one, as the server does.
        if let Some(tag) = members.discriminator {
            let name = new_name.unwrap_or_else(|| {
                current(mutable, "username")
                    .as_str()
                    .unwrap_or_default()
                    .to_owned()
            });
            let mine = current(mutable, "discriminator");
            let others_have = |tag: &str| {
                self.users.iter().any(|(id, user)| {
                    *id != self.me_id
                        && user["username"]
                            .as_str()
                            .is_some_and(|other| other.eq_ignore_ascii_case(&name))
                        && user["discriminator"].as_str() == Some(tag)
                })
            };
            let chosen = if others_have(&tag) {
                (1..=9999)
                    .map(|number| format!("{number:04}"))
                    .find(|candidate| !others_have(candidate))
                    .unwrap_or(tag)
            } else {
                tag
            };
            if json!(chosen) != mine {
                change.set.push(("discriminator", json!(chosen)));
            }
        }
        if let Some(name) = members.global_name {
            change.set.push(("global_name", json!(name)));
        }

        // `UserAccountProfileService.processProfileUpdates`, in its order.
        if let Some(bio) = members.bio
            && json!(bio) != current(mutable, "bio")
        {
            mutable.profile.check(Counter::Bio, config)?;
            if let Some(text) = &bio
                && utf16_len(text) > config.bio_max
            {
                let max = config.bio_max;
                let unit = if max == 1 { "character" } else { "characters" };
                return Err(Refused::form_message(
                    "bio",
                    "CONTENT_EXCEEDS_MAX_LENGTH",
                    &format!("Text must not exceed {max} {unit}."),
                ));
            }
            // Then `sanitizeCustomEmojis` without a guild (`:151-162`): the stored bio, the
            // answer and `USER_UPDATE` carry the rewritten text.
            let bio = bio.map(|text| {
                let known = |id: u64| self.chat.emoji_animated(Snowflake(id)).is_some();
                rewrite_bio_emoji(&text, &known, config.global_expressions)
            });
            change.counted.push(Counter::Bio);
            change.set.push(("bio", json!(bio)));
        }
        if let Some(pronouns) = members.pronouns
            && json!(pronouns) != current(mutable, "pronouns")
        {
            mutable.profile.check(Counter::Pronouns, config)?;
            change.counted.push(Counter::Pronouns);
            change.set.push(("pronouns", json!(pronouns)));
        }
        if let Some(color) = members.accent_color
            && json!(color) != current(mutable, "accent_color")
        {
            mutable.profile.check(Counter::AccentColor, config)?;
            change.counted.push(Counter::AccentColor);
            change.set.push(("accent_color", json!(color)));
        }
        if let Some(zone) = members.timezone {
            change.set.push(("timezone", json!(zone)));
        }
        if let Some(flags) = members.timezone_privacy_flags {
            change.set.push(("timezone_privacy_flags", json!(flags)));
        }
        match members.avatar {
            None => {}
            Some(None) => {
                change.set.push(("avatar", Value::Null));
                change.set.push(("avatar_color", Value::Null));
            }
            Some(Some(upload)) => {
                mutable.profile.check(Counter::Avatar, config)?;
                self.check_picture("avatar", &upload)?;
                if upload.animated && !config.animated_avatar {
                    return Err(Refused::form_message(
                        "avatar",
                        "ANIMATED_AVATARS_REQUIRE_PREMIUM",
                        "Animated avatars require Premium.",
                    ));
                }
                change.counted.push(Counter::Avatar);
                change.set.push(("avatar", json!(upload.hash)));
                change
                    .pictures
                    .push((PictureKind::Avatar, upload.hash, upload.picture));
            }
        }
        match members.banner {
            None => {}
            Some(None) => {
                change.set.push(("banner", Value::Null));
                change.set.push(("banner_color", Value::Null));
            }
            Some(Some(upload)) => {
                if !config.banner {
                    return Err(Refused::form_message(
                        "banner",
                        "BANNERS_REQUIRE_PREMIUM",
                        "Banners require Premium.",
                    ));
                }
                mutable.profile.check(Counter::Banner, config)?;
                self.check_picture("banner", &upload)?;
                change.counted.push(Counter::Banner);
                change.set.push(("banner", json!(upload.hash)));
                change
                    .pictures
                    .push((PictureKind::Banner, upload.hash, upload.picture));
            }
        }
        Ok((change, answered))
    }

    /// `prepareAssetUpload`: the size, then the format.
    pub(crate) fn check_picture(&self, path: &'static str, upload: &Upload) -> Result<(), Refused> {
        let max = self.profile_config.avatar_max_size;
        if u64::try_from(upload.picture.bytes.len()).unwrap_or(u64::MAX) > max {
            return Err(Refused::form_message(
                path,
                "IMAGE_SIZE_EXCEEDS_LIMIT",
                &format!("Image size exceeds {max} bytes."),
            ));
        }
        if !upload.readable {
            return Err(invalid_image(path));
        }
        Ok(())
    }

    /// Whether another account holds `name` (any case).
    pub(crate) fn username_taken(&self, name: &str) -> bool {
        let others = self
            .users
            .iter()
            .filter(|(id, _)| **id != self.me_id)
            .filter_map(|(_, user)| user["username"].as_str());
        self.profile_config
            .taken_usernames
            .iter()
            .map(String::as_str)
            .chain(others)
            .any(|taken| taken.eq_ignore_ascii_case(name))
    }

    /// Applies `change`: whether anything changed, and whether a public member did.
    fn apply_profile(&self, mutable: &mut Mutable, change: Change) -> (bool, bool) {
        let now = Instant::now();
        for counter in change.counted {
            mutable
                .profile
                .changes
                .entry(counter)
                .or_default()
                .push(now);
        }
        for (kind, hash, picture) in change.pictures {
            mutable.profile.pictures.insert((kind, hash), picture);
        }
        self.set_own(mutable, change.set)
    }

    /// Sets members of the private user: whether anything changed, and whether a public
    /// member did.
    fn set_own(
        &self,
        mutable: &mut Mutable,
        set: impl IntoIterator<Item = (impl Into<String>, Value)>,
    ) -> (bool, bool) {
        let (mut changed, mut public) = (false, false);
        for (key, value) in set {
            let key = key.into();
            if self.own_value(mutable, &key) != value {
                changed = true;
                public |= PUBLIC_MEMBERS.contains(&key.as_str());
            }
            mutable.profile.own.insert(key, value);
        }
        (changed, public)
    }

    /// `PATCH /users/@me`: `mention_flags` (`shell.rs`) and the profile members, validated
    /// together and applied together. The private user, and the identity check's token when
    /// the username changed; `USER_UPDATE` and `GUILD_MEMBER_UPDATE` as the server sends them.
    pub(crate) fn patch_me(
        &self,
        body: &Value,
        token: Option<&str>,
    ) -> Result<(Value, Option<String>), Refused> {
        let Some(fields) = body.as_object() else {
            return Err(invalid_format("body"));
        };
        let wanted = crate::shell::mention_flags(fields)?;
        let mut mutable = self.lock();
        let (change, answered) = self.profile_change(&mut mutable, fields, body, token)?;
        let mut changed = wanted.is_some_and(|flags| flags != mutable.mention_flags);
        if let Some(flags) = wanted {
            mutable.mention_flags = flags;
        }
        let (profile_changed, public) = self.apply_profile(&mut mutable, change);
        changed |= profile_changed;
        let user = self.user_now(&mutable);
        let members = if public {
            self.member_updates(&mutable, self.me_id, &partial_user(&user))
        } else {
            Vec::new()
        };
        drop(mutable);
        if changed {
            self.dispatch("USER_UPDATE", user.clone());
        }
        for member in members {
            self.dispatch("GUILD_MEMBER_UPDATE", member);
        }
        Ok((user, answered))
    }

    /// `POST /users/@me/profile-badges/preview` (#1569, `UserProfileBadgePreviewService`):
    /// every badge the own profile fixture holds, each with whether the request's
    /// `hidden_profile_badges` hides it, and the badges other people would see. Nothing is
    /// stored. The four variants are checked as booleans but do not change a badge's label
    /// here (the fixtures' badges have no variants).
    pub(crate) fn preview_badges(&self, body: &Value) -> Result<Value, Refused> {
        let Some(fields) = body.as_object() else {
            return Err(invalid_format("body"));
        };
        let hidden: Vec<&str> = match fields.get("hidden_profile_badges") {
            None | Some(Value::Null) => Vec::new(),
            Some(Value::Array(keys)) => keys
                .iter()
                .map(|key| {
                    key.as_str()
                        .ok_or_else(|| invalid_format("hidden_profile_badges"))
                })
                .collect::<Result<_, _>>()?,
            Some(_) => return Err(invalid_format("hidden_profile_badges")),
        };
        for variant in [
            "premium_badge_masked",
            "premium_badge_timestamp_hidden",
            "operator_pass_badge_timestamp_hidden",
            "operator_pass_badge_count_hidden",
        ] {
            if fields.get(variant).is_some_and(|value| !value.is_boolean()) {
                return Err(invalid_format(variant));
            }
        }
        let held: Vec<Value> = self
            .fixture_profile(self.me_id)
            .and_then(|profile| profile.get("profile_badges"))
            .and_then(Value::as_array)
            .cloned()
            .unwrap_or_default();
        let mut own_badges = Vec::with_capacity(held.len());
        let mut profile_badges = Vec::new();
        for badge in held {
            let key = badge.get("key").and_then(Value::as_str).unwrap_or_default();
            let is_hidden = hidden.contains(&key);
            if !is_hidden {
                profile_badges.push(badge.clone());
            }
            let mut own = badge;
            if let Some(object) = own.as_object_mut() {
                object.insert("hidden".to_owned(), Value::Bool(is_hidden));
            }
            own_badges.push(own);
        }
        Ok(json!({ "profile_badges": profile_badges, "own_badges": own_badges }))
    }

    /// `GUILD_MEMBER_UPDATE` of `user` in every community of the scenario they are in, by
    /// community id, each with `partial` as its user.
    fn member_updates(&self, mutable: &Mutable, user: Snowflake, partial: &Value) -> Vec<Value> {
        let mut guilds: Vec<_> = mutable.admin.guilds.iter().collect();
        guilds.sort_by_key(|(id, _)| **id);
        guilds
            .into_iter()
            .filter_map(|(guild, admin)| {
                let mut member = admin
                    .members
                    .iter()
                    .find(|member| snowflake(&member["user"]["id"]) == Some(user))?
                    .clone();
                member["user"] = partial.clone();
                if member["communication_disabled_until"].is_null()
                    && let Some(fields) = member.as_object_mut()
                {
                    fields.remove("communication_disabled_until");
                }
                member["guild_id"] = json!(guild.to_string());
                Some(member)
            })
            .collect()
    }

    /// `GET /users/{id}/profile` with the changes made since the server started.
    pub(crate) fn overlay_profile(&self, user: Snowflake, profile: &mut Value) {
        let mutable = self.lock();
        if user == self.me_id {
            for (key, value) in &mutable.profile.own {
                let part = if PROFILE_MEMBERS.contains(&key.as_str()) {
                    "user_profile"
                } else if PUBLIC_MEMBERS.contains(&key.as_str()) {
                    "user"
                } else {
                    continue;
                };
                if profile[part].is_object() {
                    profile[part][key] = value.clone();
                }
            }
        } else if let Some(changed) = mutable.profile.others.get(&user) {
            for (key, value) in changed {
                let part = if PROFILE_MEMBERS.contains(&key.as_str()) {
                    "user_profile"
                } else {
                    "user"
                };
                if profile[part].is_object() {
                    profile[part][key] = value.clone();
                }
            }
        }
    }

    /// The uploaded picture a media path names: its content type and bytes.
    pub(crate) fn uploaded_picture(&self, path: &str) -> Option<(String, Vec<u8>)> {
        let asset = AssetPath::parse(path)?;
        if asset.per_guild || asset.owner != self.me_id.to_string() {
            return None;
        }
        let kind = match asset.kind {
            Kind::Avatar => PictureKind::Avatar,
            Kind::Banner => PictureKind::Banner,
            _ => return None,
        };
        let mutable = self.lock();
        let picture = mutable
            .profile
            .pictures
            .get(&(kind, asset.hash.to_owned()))?;
        Some((picture.content_type.clone(), picture.bytes.clone()))
    }

    /// The names of the scenario's profile steps, in file order.
    pub(crate) fn profile_step_names(&self) -> Vec<String> {
        self.profile_config
            .remote
            .iter()
            .map(|step| step.name.clone())
            .collect()
    }

    /// Plays the profile step called `name`.
    pub(crate) fn run_profile_step(&self, name: &str) -> Result<(), ProfileScriptError> {
        let step = self
            .profile_config
            .remote
            .iter()
            .find(|step| step.name == name)
            .ok_or_else(|| ProfileScriptError::UnknownStep(name.to_owned()))?;
        let values: Vec<(String, Value)> = step
            .set
            .iter()
            .map(|(key, value)| {
                (
                    key.clone(),
                    serde_json::to_value(value).unwrap_or(Value::Null),
                )
            })
            .chain(step.clear.iter().map(|key| (key.clone(), Value::Null)))
            .collect();
        let user = step.user_id.unwrap_or(self.me_id);
        let mut mutable = self.lock();
        if user == self.me_id {
            let (changed, public) = self.set_own(&mut mutable, values);
            let own = self.user_now(&mutable);
            let members = if public {
                self.member_updates(&mutable, user, &partial_user(&own))
            } else {
                Vec::new()
            };
            drop(mutable);
            if changed {
                self.dispatch("USER_UPDATE", own);
            }
            for member in members {
                self.dispatch("GUILD_MEMBER_UPDATE", member);
            }
        } else {
            let changed = mutable.profile.others.entry(user).or_default();
            for (key, value) in values {
                changed.insert(key, value);
            }
            let mut partial = self
                .users
                .get(&user)
                .map(partial_user)
                .unwrap_or_else(|| json!({"id": user.to_string()}));
            for (key, value) in &mutable.profile.others[&user] {
                if PUBLIC_MEMBERS.contains(&key.as_str()) {
                    partial[key] = value.clone();
                }
            }
            let members = self.member_updates(&mutable, user, &partial);
            drop(mutable);
            for member in members {
                self.dispatch("GUILD_MEMBER_UPDATE", member);
            }
        }
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn texts_are_normalized_and_counted_in_utf16() {
        assert_eq!(normalize("  a\u{200b}b\u{7}  "), "ab");
        assert_eq!(utf16_len("😀"), 2);
        assert!(bounded_text("bio", &json!("😀".repeat(161)), 320).is_err());
        assert!(bounded_text("bio", &json!("😀".repeat(160)), 320).is_ok());
    }

    #[test]
    fn rate_limit_message_counts_minutes() {
        let refused = rate_limited(Counter::AccentColor, Duration::from_secs(61));
        assert_eq!(
            refused.field_message.as_deref(),
            Some(
                "You've changed your accent color too often recently. Please try again in 2 minutes."
            )
        );
        let refused = rate_limited(Counter::Bio, Duration::from_secs(5));
        assert!(refused.field_message.unwrap().ends_with("in 1 minute."));
    }

    #[test]
    fn state_debug_shows_counts_only() {
        let mut state = ProfileState::default();
        state.own.insert("bio".to_owned(), json!("secret-bio-mark"));
        let shown = format!("{state:?}");
        assert!(!shown.contains("secret-bio-mark"), "{shown}");
    }

    #[test]
    fn remote_steps_are_checked() {
        let mut config = ProfileConfig::default();
        config.remote.push(RemoteStep {
            name: "bad".to_owned(),
            user_id: None,
            set: BTreeMap::from([("email".to_owned(), toml::Value::from("x"))]),
            clear: Vec::new(),
        });
        assert!(config.check().is_err());
    }

    /// The emoji of the `profile_bio` scenario's guild.
    const WAVE: u64 = 1_554_247_000_000_000_051;
    const PARTY: u64 = 1_554_247_000_000_000_052;

    #[test]
    fn rewriting_table() {
        let known = |id: u64| id == WAVE || id == PARTY;
        // (bio, with global expressions, without)
        let table: &[(&str, &str, &str)] = &[
            // Known: kept with the grant, its name without.
            (
                "hi <:wave:1554247000000000051>",
                "hi <:wave:1554247000000000051>",
                "hi :wave:",
            ),
            (
                "<a:party:1554247000000000052>!",
                "<a:party:1554247000000000052>!",
                ":party:!",
            ),
            // Unknown: its name either way, still or animated.
            ("<:gone:1>", ":gone:", ":gone:"),
            ("<a:gone:2>", ":gone:", ":gone:"),
            // An id past 64 bits is no emoji of the instance.
            ("<:big:99999999999999999999999>", ":big:", ":big:"),
            // The name as written is kept, not the emoji's current one.
            (
                "<:hello:1554247000000000051>",
                "<:hello:1554247000000000051>",
                ":hello:",
            ),
            // Two in a row.
            (
                "<:wave:1554247000000000051><:gone:3>",
                "<:wave:1554247000000000051>:gone:",
                ":wave::gone:",
            ),
            // Inside inline code and a fence: kept.
            (
                "`<:gone:1>` <:gone:1>",
                "`<:gone:1>` :gone:",
                "`<:gone:1>` :gone:",
            ),
            (
                "```\n<:gone:1>\n``` <:gone:1>",
                "```\n<:gone:1>\n``` :gone:",
                "```\n<:gone:1>\n``` :gone:",
            ),
            // An unclosed fence or backtick protects nothing.
            ("``` <:gone:1>", "``` :gone:", "``` :gone:"),
            ("` <:gone:1>", "` :gone:", "` :gone:"),
            // An inline span that starts inside a fence is not one.
            (
                "```a`b``` <:gone:1>`",
                "```a`b``` :gone:`",
                "```a`b``` :gone:`",
            ),
            // Not emoji: no name, no id, a letter in the id, no `>`, a stray `a`.
            (
                "<::1> <:x:> <:x:1a> <:x:1 <b:x:1> <:a:x:1>",
                "<::1> <:x:> <:x:1a> <:x:1 <b:x:1> <:a:x:1>",
                "<::1> <:x:> <:x:1a> <:x:1 <b:x:1> <:a:x:1>",
            ),
            // The name is anything up to the next colon, as the server's `[^:]+`.
            ("<:a b\n😀:1>", ":a b\n😀:", ":a b\n😀:"),
            ("<<:gone:1>>", "<:gone:>", "<:gone:>"),
            // Mentions and shortcodes are not touched.
            (
                "<@1> <#2> <@&3> :smile:",
                "<@1> <#2> <@&3> :smile:",
                "<@1> <#2> <@&3> :smile:",
            ),
        ];
        for (bio, granted, plain) in table {
            assert_eq!(
                rewrite_bio_emoji(bio, &known, true),
                *granted,
                "{bio:?} granted"
            );
            assert_eq!(
                rewrite_bio_emoji(bio, &known, false),
                *plain,
                "{bio:?} not granted"
            );
        }
    }

    #[test]
    fn rewriting_never_panics_and_never_lengthens() {
        let known = |id: u64| id == WAVE;
        let pieces = [
            "<", ">", ":", "a", "1", "`", "```", "😀", "wave", "<:", "\n", "é",
        ];
        // Every sequence of four pieces.
        let n = pieces.len();
        for code in 0..n.pow(4) {
            let mut text = String::new();
            let mut rest = code;
            for _ in 0..4 {
                text.push_str(pieces[rest % n]);
                rest /= n;
            }
            for global in [false, true] {
                let out = rewrite_bio_emoji(&text, &known, global);
                assert!(utf16_len(&out) <= utf16_len(&text), "{text:?}");
            }
        }
    }
}
