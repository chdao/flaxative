//! Creating channels and categories (#663): `POST /guilds/{id}/channels`, answered as the
//! fork's API does (`fluxer_api/src/api/guild/services/channel/ChannelOperationsService.ts`,
//! `createChannel`, as of the fork's `main` at `ba98441b`; `packages/schema/src/domains/channel/ChannelRequestSchemas.ts:133-158`,
//! `primitives/ChannelValidators.ts`):
//!
//! - the user needs `MANAGE_CHANNELS` in the guild (everything for the owner and for
//!   `ADMINISTRATOR`): else `403 MISSING_PERMISSIONS`;
//! - `type` is one of text, voice, category, announcement, link, forum or media; `parent_id`
//!   a category of the guild (`INVALID_PARENT_CHANNEL`, `PARENT_MUST_BE_CATEGORY`), and none
//!   for a category (`CATEGORIES_CANNOT_HAVE_PARENTS`; `ChannelHelpers.ts`);
//! - the name is normalised (`GeneralChannelNameType`: invisible characters dropped,
//!   whitespace collapsed, trimmed) and must keep 1–100 characters
//!   (`NAME_EMPTY_AFTER_NORMALIZATION`, `STRING_LENGTH_INVALID`); a text, announcement,
//!   forum or media channel's is then lower case with dashes for spaces and without
//!   `DISALLOWED_CHARS` (`ChannelNameType`), the guild having no
//!   `TEXT_CHANNEL_FLEXIBLE_NAMES`; a custom emoji token (`<:name:id>`, `<a:name:id>`) in it
//!   is kept verbatim (`mapChannelNameText`, the fork's `ChannelNameEmoji.ts`);
//! - a link channel needs an `http(s)` URL;
//! - at most [`MAX_GUILD_CHANNELS`] channels in a guild and [`MAX_CHANNELS_PER_CATEGORY`] in
//!   a category (`MAX_GUILD_CHANNELS`, `MAX_CATEGORY_CHANNELS`);
//! - the new channel goes last among its siblings, takes its category's permission
//!   overwrites, goes out as `CHANNEL_CREATE` and comes back as the answer. Later `READY`s
//!   list it. Voice in a new voice channel is not simulated.

use fluxer_proto::{Permissions, Snowflake};
use serde_json::{Value, json};

use crate::chat::{Refused, snowflake};
use crate::scenario::{Mutable, World};

/// `MAX_GUILD_CHANNELS` (`packages/constants/src/LimitConstants.ts`).
pub(crate) const MAX_GUILD_CHANNELS: usize = 500;
/// `MAX_CHANNELS_PER_CATEGORY`.
pub(crate) const MAX_CHANNELS_PER_CATEGORY: usize = 50;
/// `GeneralChannelNameType`: 1 to 100 characters.
const MAX_NAME: usize = 100;

const GUILD_TEXT: u64 = 0;
const GUILD_VOICE: u64 = 2;
const GUILD_CATEGORY: u64 = 4;
const GUILD_LINK: u64 = 998;
/// The types `ChannelCreateRequest` takes (text, voice, category, announcement, forum,
/// media, link).
const CREATABLE: [u64; 7] = [
    GUILD_TEXT,
    GUILD_VOICE,
    GUILD_CATEGORY,
    5,
    15,
    16,
    GUILD_LINK,
];
/// The types whose name `createChannel` passes through `ChannelNameType` (`textNamed`).
const TEXT_NAMED: [u64; 4] = [GUILD_TEXT, 5, 15, 16];
/// `DISALLOWED_CHARS` of `ChannelNameType`.
const DISALLOWED: &str = " !\"#$%&'()*+,/:;<=>?@[\\]^`{|}~";
/// `VOICE_CHANNEL_BITRATE_DEFAULT`, `VOICE_CHANNEL_CONNECTION_LIMIT_DEFAULT`.
const DEFAULT_BITRATE: u64 = 64_000;
const DEFAULT_CONNECTION_LIMIT: u64 = 5;

/// `permissions.missing_permissions` of the server's English messages.
const MISSING_PERMISSIONS: &str = "You don't have the permissions required to perform this action.";

impl World {
    /// `POST /guilds/{guild}/channels`.
    pub(crate) fn create_guild_channel(
        &self,
        guild: Snowflake,
        body: &Value,
    ) -> Result<Value, Refused> {
        let kind = body["type"]
            .as_u64()
            .filter(|kind| CREATABLE.contains(kind))
            .ok_or_else(|| Refused::form("type", "BASE_TYPE_CHOICES"))?;
        let name = channel_name(kind, &body["name"])?;
        let url = match (kind, &body["url"]) {
            (GUILD_LINK, Value::String(url))
                if url.starts_with("https://") || url.starts_with("http://") =>
            {
                Value::String(url.clone())
            }
            (GUILD_LINK, _) => {
                return Err(Refused::form_message(
                    "url",
                    "URL_INVALID",
                    "Must be a valid URL.",
                ));
            }
            _ => Value::Null,
        };
        let parent = match &body["parent_id"] {
            Value::Null => None,
            value => Some(
                snowflake(value)
                    .ok_or_else(|| Refused::form("parent_id", "SNOWFLAKE_TYPE_INVALID"))?,
            ),
        };

        let mut mutable = self.lock();
        let payload = self
            .member_guild(&mutable, guild)
            .ok_or_else(|| Refused::new(404, "UNKNOWN_GUILD", "Community wasn't found."))?;
        if !my_guild_permissions(&payload, self.me_id).contains(Permissions::MANAGE_CHANNELS) {
            return Err(Refused::new(
                403,
                "MISSING_PERMISSIONS",
                MISSING_PERMISSIONS,
            ));
        }
        let channels = self.guild_channels(&mutable, &payload, guild);
        if channels.len() >= MAX_GUILD_CHANNELS {
            return Err(Refused::new(
                400,
                "MAX_GUILD_CHANNELS",
                &format!("You've reached the maximum of {MAX_GUILD_CHANNELS} community channels."),
            ));
        }
        let category = match parent {
            None => None,
            Some(parent) => {
                // `ChannelHelpers.assertValidParentCategory`.
                if kind == GUILD_CATEGORY {
                    return Err(Refused::form_message(
                        "parent_id",
                        "CATEGORIES_CANNOT_HAVE_PARENTS",
                        "Categories can't have parents.",
                    ));
                }
                let category = channels
                    .iter()
                    .find(|channel| snowflake(&channel["id"]) == Some(parent))
                    .ok_or_else(|| {
                        Refused::form_message(
                            "parent_id",
                            "INVALID_PARENT_CHANNEL",
                            "Invalid parent channel.",
                        )
                    })?;
                if category["type"].as_u64() != Some(GUILD_CATEGORY) {
                    return Err(Refused::form_message(
                        "parent_id",
                        "PARENT_MUST_BE_CATEGORY",
                        "Parent must be a category.",
                    ));
                }
                let children = channels
                    .iter()
                    .filter(|channel| snowflake(&channel["parent_id"]) == Some(parent))
                    .count();
                if children >= MAX_CHANNELS_PER_CATEGORY {
                    return Err(Refused::new(
                        400,
                        "MAX_CATEGORY_CHANNELS",
                        &format!(
                            "You've reached the maximum of {MAX_CHANNELS_PER_CATEGORY} category \
                             channels."
                        ),
                    ));
                }
                Some(category.clone())
            }
        };
        // `getNextGlobalChannelPosition`: after every sibling.
        let position = channels
            .iter()
            .filter(|channel| snowflake(&channel["parent_id"]) == parent)
            .filter_map(|channel| channel["position"].as_i64())
            .max()
            .map_or(0, |last| last + 1);
        let id = Self::new_id(&mut mutable);
        let mut channel = json!({
            "id": id.to_string(),
            "guild_id": guild.to_string(),
            "name": name,
            "topic": null,
            "type": kind,
            "position": position,
            "parent_id": parent.map(|parent| parent.to_string()),
            "last_message_id": null,
            "last_pin_timestamp": null,
            "permission_overwrites": category
                .as_ref()
                .map_or_else(|| json!([]), |category| category["permission_overwrites"].clone()),
            "nsfw": false,
            "rate_limit_per_user": 0,
        });
        if kind == GUILD_VOICE {
            channel["bitrate"] = json!(body["bitrate"].as_u64().unwrap_or(DEFAULT_BITRATE));
            channel["user_limit"] = json!(body["user_limit"].as_u64().unwrap_or(0));
            channel["voice_connection_limit"] = json!(
                body["voice_connection_limit"]
                    .as_u64()
                    .unwrap_or(DEFAULT_CONNECTION_LIMIT)
            );
        }
        if kind == GUILD_LINK {
            channel["url"] = url;
        }
        mutable.extra_channels.insert(id, Some(guild));
        mutable.created_channels.push(channel.clone());
        drop(mutable);
        self.dispatch("CHANNEL_CREATE", channel.clone());
        Ok(channel)
    }

    /// Every channel of a guild the user is in: its payload's and those created since.
    fn guild_channels(&self, mutable: &Mutable, payload: &Value, guild: Snowflake) -> Vec<Value> {
        payload["channels"]
            .as_array()
            .into_iter()
            .flatten()
            .cloned()
            .chain(self.created_channels_of(mutable, guild))
            .collect()
    }

    /// The channels created in `guild` while the server runs, oldest first.
    pub(crate) fn created_channels_of(&self, mutable: &Mutable, guild: Snowflake) -> Vec<Value> {
        mutable
            .created_channels
            .iter()
            .filter(|channel| snowflake(&channel["guild_id"]) == Some(guild))
            .cloned()
            .collect()
    }
}

/// The user's permissions in a `READY`-shaped guild, without channel overwrites: everything
/// for the owner and for `ADMINISTRATOR`, else `@everyone` and their roles.
fn my_guild_permissions(payload: &Value, me: Snowflake) -> Permissions {
    let guild = snowflake(&payload["id"]);
    if snowflake(&payload["properties"]["owner_id"]) == Some(me) {
        return Permissions::all();
    }
    let my_roles: Vec<Snowflake> = payload["members"]
        .as_array()
        .into_iter()
        .flatten()
        .find(|member| snowflake(&member["user"]["id"]) == Some(me))
        .and_then(|member| member["roles"].as_array())
        .into_iter()
        .flatten()
        .filter_map(snowflake)
        .collect();
    let permissions = payload["roles"]
        .as_array()
        .into_iter()
        .flatten()
        .filter(|role| {
            snowflake(&role["id"]).is_some_and(|id| Some(id) == guild || my_roles.contains(&id))
        })
        .filter_map(|role| role["permissions"].as_str()?.parse::<u64>().ok())
        .fold(Permissions::empty(), |all, bits| {
            all | Permissions::from_bits_truncate(bits)
        });
    if permissions.contains(Permissions::ADMINISTRATOR) {
        Permissions::all()
    } else {
        permissions
    }
}

/// The name as the server stores it: `GeneralChannelNameType`, then `ChannelNameType` for a
/// text channel.
pub(crate) fn channel_name(kind: u64, raw: &Value) -> Result<String, Refused> {
    let raw = raw
        .as_str()
        .ok_or_else(|| Refused::form("name", "BASE_TYPE_REQUIRED"))?;
    let name = raw
        .chars()
        .filter(|c| !c.is_control() && !is_invisible(*c))
        .collect::<String>()
        .split_whitespace()
        .collect::<Vec<_>>()
        .join(" ");
    if name.is_empty() {
        return Err(Refused::form_message(
            "name",
            "NAME_EMPTY_AFTER_NORMALIZATION",
            "Name can't be empty after normalization.",
        ));
    }
    let length_error = || {
        Refused::form_message(
            "name",
            "STRING_LENGTH_INVALID",
            "String length must be between 1 and 100 characters.",
        )
    };
    if name.chars().count() > MAX_NAME {
        return Err(length_error());
    }
    // `textNamed`: text, announcement, forum and media channels.
    if !TEXT_NAMED.contains(&kind) {
        return Ok(name);
    }
    // The text between custom emoji tokens; the tokens as written (`mapChannelNameText`).
    let mut text = String::with_capacity(name.len());
    let mut at = 0;
    for token in custom_emoji_tokens(&name) {
        text.push_str(&text_named(&name[at..token.start]));
        text.push_str(&name[token.clone()]);
        at = token.end;
    }
    text.push_str(&text_named(&name[at..]));
    let text = if text.is_empty() {
        "-".to_owned()
    } else {
        text
    };
    if text.chars().count() > MAX_NAME {
        return Err(length_error());
    }
    Ok(text)
}

/// `ChannelNameType`'s transform of a text: lower case, each run of white space a dash,
/// without `DISALLOWED_CHARS`.
fn text_named(text: &str) -> String {
    let mut out = String::with_capacity(text.len());
    let mut space = false;
    for c in text.to_lowercase().chars() {
        if c.is_whitespace() {
            if !space {
                out.push('-');
            }
            space = true;
            continue;
        }
        space = false;
        if !DISALLOWED.contains(c) {
            out.push(c);
        }
    }
    out
}

/// The byte ranges of the custom emoji tokens of `name`, left to right
/// (`<(a)?:([A-Za-z0-9_]{2,32}):([1-9][0-9]{0,19})>`).
fn custom_emoji_tokens(name: &str) -> Vec<std::ops::Range<usize>> {
    let token_len = |rest: &str| -> Option<usize> {
        let body = rest.strip_prefix('<')?;
        let body = body.strip_prefix("a:").or_else(|| body.strip_prefix(':'))?;
        let emoji = body
            .bytes()
            .take_while(|b| b.is_ascii_alphanumeric() || *b == b'_')
            .count();
        if !(2..=32).contains(&emoji) {
            return None;
        }
        let id = body[emoji..].strip_prefix(':')?;
        let digits = id.bytes().take_while(u8::is_ascii_digit).count();
        if digits == 0 || digits > 20 || id.starts_with('0') {
            return None;
        }
        id[digits..].strip_prefix('>')?;
        Some(rest.len() - id.len() + digits + 1)
    };
    let mut found = Vec::new();
    let mut at = 0;
    while let Some(offset) = name[at..].find('<') {
        let start = at + offset;
        match token_len(&name[start..]) {
            Some(len) => {
                found.push(start..start + len);
                at = start + len;
            }
            None => at = start + 1,
        }
    }
    found
}

/// The zero-width and direction characters `stripInvisibles` drops.
fn is_invisible(c: char) -> bool {
    matches!(
        c,
        '\u{200B}'..='\u{200F}' | '\u{202A}'..='\u{202E}' | '\u{2060}'..='\u{2064}' | '\u{FEFF}'
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn text_names_are_lower_case_with_dashes() {
        assert_eq!(
            channel_name(GUILD_TEXT, &json!("  Board   Games! ")).unwrap(),
            "board-games"
        );
        assert_eq!(channel_name(GUILD_TEXT, &json!("???")).unwrap(), "-");
    }

    #[test]
    fn text_names_keep_custom_emoji_tokens() {
        assert_eq!(
            channel_name(
                GUILD_TEXT,
                &json!("Party <a:Party_Time:1100000000000000002> Room <:Wave:12>!")
            )
            .unwrap(),
            "party-<a:Party_Time:1100000000000000002>-room-<:Wave:12>"
        );
        // A malformed token is text like any other.
        assert_eq!(channel_name(GUILD_TEXT, &json!("<:W:12>")).unwrap(), "w12");
        // Other names keep them as they keep everything.
        assert_eq!(
            channel_name(GUILD_VOICE, &json!("Hang <:Wave:12> out")).unwrap(),
            "Hang <:Wave:12> out"
        );
    }

    #[test]
    fn announcement_forum_and_media_names_are_text_names() {
        for kind in [5, 15, 16] {
            assert_eq!(channel_name(kind, &json!("Big News")).unwrap(), "big-news");
        }
    }

    #[test]
    fn other_names_keep_their_case_and_spaces() {
        assert_eq!(
            channel_name(GUILD_VOICE, &json!(" Board \u{200B}  Games ")).unwrap(),
            "Board Games"
        );
    }

    #[test]
    fn empty_and_long_names_are_refused() {
        let empty = channel_name(GUILD_CATEGORY, &json!(" \u{200B} ")).unwrap_err();
        assert_eq!(
            empty.field,
            Some(("name", "NAME_EMPTY_AFTER_NORMALIZATION"))
        );
        let long = channel_name(GUILD_CATEGORY, &json!("x".repeat(101))).unwrap_err();
        assert_eq!(long.field, Some(("name", "STRING_LENGTH_INVALID")));
    }
}
