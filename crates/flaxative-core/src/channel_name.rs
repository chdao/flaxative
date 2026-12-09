//! Custom (and animated) emoji in channel names: the message token `<:name:id>` (static) or
//! `<a:name:id>` (animated), in `channel.name` as read (the server sends them in
//! `rich_name`, with a plain `name` for older clients; `fluxer_proto::Channel` reads the rich
//! one into `name`) (the fork's
//! `packages/schema/src/primitives/ChannelNameEmoji.ts`). The name is 2 to 32 of
//! `[A-Za-z0-9_]`, the id a snowflake without a leading zero; anything else stays text.
//!
//! ```text
//! channel_name::custom_emoji("<a:party:123> lobby")   // one token: party, 123, animated
//! channel_name::plain("<a:party:123> lobby")          // ":party: lobby"
//! channel_name::token(&emoji)                          // what a pick puts in a name field
//! ```
//!
//! Places that draw images draw the token (`flaxative-ui`'s `emoji_text`); places that cannot
//! (the window title, OS notifications, pick lists, the composer's text, read aloud) show
//! [`plain`].
//!
//! The name field shows and edits the plain form too (`General Zod :PlantRub:`) while the
//! name it saves keeps the tokens, as the fork's web field does (`channelNameFromPlainText`):
//! each emoji of the name is pinned to its `:name:` in the text ([`plain_with_pins`]); an
//! edit moves the pins after it and drops those it touched ([`edit_range`], [`move_pins`]),
//! so an emoji left alone keeps its own id even beside another of the same name. A `:name:`
//! no pin covers takes, the k-th of its name, the k-th token of that name the field knows
//! (the name it opened with, then picks), else the last ([`EmojiNames`]). On save, a `:name:`
//! still text is looked up among the channel's community's custom emoji, exact name, lowest
//! id ([`resolve`]); anything else stays text.
//!
//! ```text
//! plain("General Zod <a:PlantRub:15>")                        // "General Zod :PlantRub:"
//! stored("<:ab:1> <:ab:2>", ":ab: x :ab:", &names)                // "<:ab:1> x <:ab:2>"
//! ```

use std::borrow::Cow;
use std::collections::BTreeMap;
use std::ops::Range;

use fluxer_proto::Snowflake;

use crate::App;
use crate::chat::EmojiRef;
use crate::chat::autocomplete::Place;

/// The shortest and longest custom emoji name a token may carry.
const NAME_LEN: std::ops::RangeInclusive<usize> = 2..=32;
/// The longest id: `[1-9][0-9]{0,19}`.
const ID_MAX_DIGITS: usize = 20;
/// The longest channel name, in characters (`ChannelNameType`: 1 to 100).
pub const MAX_CHARS: usize = 100;

/// A custom emoji token found in a name.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct CustomEmojiToken<'a> {
    /// Where the token is, in bytes.
    pub range: Range<usize>,
    pub id: Snowflake,
    pub name: &'a str,
    pub animated: bool,
}

/// The well-formed token starting at the start of `text`, and its length.
fn token_at(text: &str) -> Option<(usize, Snowflake, &str, bool)> {
    let rest = text.strip_prefix('<')?;
    let (animated, rest) = match rest.strip_prefix("a:") {
        Some(rest) => (true, rest),
        None => (false, rest.strip_prefix(':')?),
    };
    let name_len = rest
        .bytes()
        .take_while(|b| b.is_ascii_alphanumeric() || *b == b'_')
        .count();
    if !NAME_LEN.contains(&name_len) {
        return None;
    }
    let name = &rest[..name_len];
    let rest = rest[name_len..].strip_prefix(':')?;
    let digits = rest.bytes().take_while(u8::is_ascii_digit).count();
    if digits == 0 || digits > ID_MAX_DIGITS || rest.starts_with('0') {
        return None;
    }
    rest[digits..].strip_prefix('>')?;
    // Twenty digits may pass the largest snowflake: such a token stays text.
    let id: u64 = rest[..digits].parse().ok()?;
    let len = text.len() - rest.len() + digits + 1;
    Some((len, Snowflake(id), name, animated))
}

/// The custom emoji tokens of `name`, in order, left to right without overlaps (as the
/// global regular expression of `ChannelNameEmoji.ts` finds them).
#[must_use]
pub fn custom_emoji(name: &str) -> Vec<CustomEmojiToken<'_>> {
    let mut found = Vec::new();
    let mut at = 0;
    while let Some(offset) = name[at..].find('<') {
        let start = at + offset;
        match token_at(&name[start..]) {
            Some((len, id, emoji, animated)) => {
                found.push(CustomEmojiToken {
                    range: start..start + len,
                    id,
                    name: emoji,
                    animated,
                });
                at = start + len;
            }
            None => at = start + 1,
        }
    }
    found
}

/// Whether `name` holds a custom emoji token.
#[must_use]
pub fn has_custom_emoji(name: &str) -> bool {
    name.contains('<') && !custom_emoji(name).is_empty()
}

/// `name` for places that cannot draw images: each custom emoji token becomes `:name:`
/// (`channelNamePlainText`).
#[must_use]
pub fn plain(name: &str) -> Cow<'_, str> {
    if !name.contains('<') {
        return Cow::Borrowed(name);
    }
    let tokens = custom_emoji(name);
    if tokens.is_empty() {
        return Cow::Borrowed(name);
    }
    let mut out = String::with_capacity(name.len());
    let mut at = 0;
    for token in tokens {
        out.push_str(&name[at..token.range.start]);
        out.push(':');
        out.push_str(token.name);
        out.push(':');
        at = token.range.end;
    }
    out.push_str(&name[at..]);
    Cow::Owned(out)
}

/// What a picked emoji puts in a channel name: a custom emoji's token, a Unicode emoji's
/// characters (`channelNameTextForEmoji`).
#[must_use]
pub fn token(emoji: &EmojiRef) -> String {
    match emoji {
        EmojiRef::Unicode(surrogates) => surrogates.clone(),
        EmojiRef::Custom { id, name, animated } => {
            format!("<{}:{name}:{}>", if *animated { "a" } else { "" }, id.0)
        }
    }
}

/// What a picked emoji puts in the name field's text: a custom emoji's `:name:` (its token
/// is in the field's [`EmojiNames`]), a Unicode emoji's characters.
#[must_use]
pub fn text(emoji: &EmojiRef) -> String {
    match emoji {
        EmojiRef::Unicode(surrogates) => surrogates.clone(),
        EmojiRef::Custom { name, .. } => format!(":{name}:"),
    }
}

/// The custom emoji a name field knows by name, each name's tokens in order: those of the
/// name it opened with, then those picked or completed in it since (`channelNameEmojiTokensInOrder`
/// and the picks). A `:name:` of the field's text that no pin covers ([`from_plain`]) takes,
/// as the k-th `:name:` of that name, the k-th token of that name, else the last one
/// ([`EmojiNames::lookup`], `channelNameEmojiPositionalLookup`).
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct EmojiNames(BTreeMap<String, Vec<String>>);

impl EmojiNames {
    /// The tokens of `name` (a name as stored), by their names, in order.
    #[must_use]
    pub fn of(name: &str) -> Self {
        let mut names = Self::default();
        names.learn(name);
        names
    }

    /// Adds the tokens of `name` (a name as stored) that are not known yet, after those of
    /// their names: a name's tokens keep the order they were first seen in.
    pub fn learn(&mut self, name: &str) {
        if !name.contains('<') {
            return;
        }
        for token in custom_emoji(name) {
            self.push(token.name, &name[token.range]);
        }
    }

    fn push(&mut self, name: &str, token: &str) {
        let list = self.0.entry(name.to_owned()).or_default();
        if !list.iter().any(|known| known == token) {
            list.push(token.to_owned());
        }
    }

    /// Adds a picked custom emoji (a Unicode emoji is its characters: nothing to know).
    pub fn insert(&mut self, emoji: &EmojiRef) {
        if let EmojiRef::Custom { name, .. } = emoji {
            self.push(name, &token(emoji));
        }
    }

    /// `self` with what `later` knows after it.
    #[must_use]
    pub fn with(mut self, later: &Self) -> Self {
        for (name, tokens) in &later.0 {
            for token in tokens {
                self.push(name, token);
            }
        }
        self
    }

    /// The token of the `occurrence`-th (from 0) `:name:` of that name: the name's token at
    /// that position, else its last.
    #[must_use]
    pub fn lookup(&self, name: &str, occurrence: usize) -> Option<&str> {
        let tokens = self.0.get(name).filter(|tokens| !tokens.is_empty())?;
        Some(tokens[occurrence.min(tokens.len() - 1)].as_str())
    }

    #[must_use]
    pub fn is_empty(&self) -> bool {
        self.0.is_empty()
    }
}

/// A custom emoji tied to the `:name:` at `range` (bytes) of a field's text
/// (`ChannelNamePin`): an emoji the name opened with or one picked there.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Pin {
    pub range: Range<usize>,
    pub token: String,
}

/// A name's plain text, with a pin for each custom emoji it holds
/// (`channelNamePlainTextWithPins`).
#[must_use]
pub fn plain_with_pins(name: &str) -> (String, Vec<Pin>) {
    let mut text = String::with_capacity(name.len());
    let mut pins = Vec::new();
    let mut at = 0;
    for token in custom_emoji(name) {
        text.push_str(&name[at..token.range.start]);
        let start = text.len();
        text.push(':');
        text.push_str(token.name);
        text.push(':');
        pins.push(Pin {
            range: start..text.len(),
            token: name[token.range.clone()].to_owned(),
        });
        at = token.range.end;
    }
    text.push_str(&name[at..]);
    (text, pins)
}

/// The edit that turned `before` into `after` (`channelNameEditRange`): `before[from..to]`
/// was replaced by `inserted` bytes. On character boundaries.
#[must_use]
pub fn edit_range(before: &str, after: &str) -> (usize, usize, usize) {
    let prefix: usize = before
        .chars()
        .zip(after.chars())
        .take_while(|(a, b)| a == b)
        .map(|(c, _)| c.len_utf8())
        .sum();
    let mut suffix = 0;
    for (a, b) in before[prefix..]
        .chars()
        .rev()
        .zip(after[prefix..].chars().rev())
    {
        if a != b {
            break;
        }
        suffix += a.len_utf8();
    }
    (prefix, before.len() - suffix, after.len() - suffix - prefix)
}

/// `pins` past an edit that replaced `[from, to)` with `inserted` bytes; the pins it
/// touched are dropped (`moveChannelNamePins`).
#[must_use]
pub fn move_pins(pins: &[Pin], from: usize, to: usize, inserted: usize) -> Vec<Pin> {
    pins.iter()
        .filter_map(|pin| {
            if pin.range.end <= from {
                Some(pin.clone())
            } else if pin.range.start >= to {
                let start = pin.range.start - to + from + inserted;
                Some(Pin {
                    range: start..start + pin.range.len(),
                    token: pin.token.clone(),
                })
            } else {
                None
            }
        })
        .collect()
}

/// The name of a pin's token, when it is one token.
fn pin_name(token: &str) -> Option<&str> {
    let found = custom_emoji(token);
    match found.as_slice() {
        [only] if only.range == (0..token.len()) => Some(only.name),
        _ => None,
    }
}

/// One `:name:` of a field's text and what it becomes.
struct Part {
    range: Range<usize>,
    token: String,
    /// Found by `resolve`: used only while the name still fits.
    optional: bool,
}

/// Turns the plain text a name field shows back into the name to save
/// (`channelNameFromPlainText`): each pinned `:name:` (pins that still cover their text) is
/// its token; any other `:name:`, the `occurrence`-th of its name, is `known`'s token, else
/// `resolve`'s, the latter only while the name stays within `max` characters. Tokens in the
/// text, other `:word:`, Unicode emoji and everything else stay as they are, so a text with
/// nothing to replace comes back byte for byte. A `:name:` is `:`, 2 to 32 of
/// `[A-Za-z0-9_]`, `:`; after one that stays text the search goes on from its closing `:`.
#[must_use]
pub fn from_plain(
    text: &str,
    pins: &[Pin],
    mut known: impl FnMut(&str, usize) -> Option<String>,
    mut resolve: impl FnMut(&str, usize) -> Option<String>,
    max: usize,
) -> String {
    let mut occurrences: BTreeMap<String, usize> = BTreeMap::new();
    let mut parts: Vec<Part> = Vec::new();
    let mut length = text.chars().count();
    // The pins that still cover their text, in order, without overlaps.
    let mut valid: Vec<(&Pin, &str)> = Vec::new();
    let mut sorted: Vec<&Pin> = pins.iter().collect();
    sorted.sort_by_key(|pin| pin.range.start);
    let mut last_end = 0;
    for pin in sorted {
        let Some(name) = pin_name(&pin.token) else {
            continue;
        };
        let covers = text.get(pin.range.clone()) == Some(format!(":{name}:").as_str());
        if pin.range.start < last_end || !covers {
            continue;
        }
        last_end = pin.range.end;
        valid.push((pin, name));
    }
    let mut scan = |from: usize,
                    to: usize,
                    occurrences: &mut BTreeMap<String, usize>,
                    parts: &mut Vec<Part>,
                    length: &mut usize| {
        let mut at = from;
        while at < to {
            let rest = &text[at..to];
            if let Some((len, ..)) = token_at(rest) {
                at += len;
                continue;
            }
            if !rest.starts_with(':') {
                at += rest.chars().next().map_or(1, char::len_utf8);
                continue;
            }
            let name_len = rest[1..]
                .bytes()
                .take_while(|b| b.is_ascii_alphanumeric() || *b == b'_')
                .count();
            if !NAME_LEN.contains(&name_len) || rest.as_bytes().get(name_len + 1) != Some(&b':') {
                at += 1;
                continue;
            }
            let name = &text[at + 1..at + 1 + name_len];
            let occurrence = occurrences.entry(name.to_owned()).or_insert(0);
            let nth = *occurrence;
            *occurrence += 1;
            let range = at..at + name_len + 2;
            if let Some(token) = known(name, nth) {
                *length = *length + token.len() - range.len();
                parts.push(Part {
                    range: range.clone(),
                    token,
                    optional: false,
                });
                at = range.end;
            } else if let Some(token) = resolve(name, nth) {
                parts.push(Part {
                    range: range.clone(),
                    token,
                    optional: true,
                });
                at = range.end;
            } else {
                // The closing `:` may open the next `:name:` (`:word:PlantRub:`).
                at = range.end - 1;
            }
        }
    };
    let mut position = 0;
    for (pin, name) in valid {
        scan(
            position,
            pin.range.start,
            &mut occurrences,
            &mut parts,
            &mut length,
        );
        *occurrences.entry(name.to_owned()).or_insert(0) += 1;
        length = length + pin.token.len() - pin.range.len();
        parts.push(Part {
            range: pin.range.clone(),
            token: pin.token.clone(),
            optional: false,
        });
        position = pin.range.end;
    }
    scan(
        position,
        text.len(),
        &mut occurrences,
        &mut parts,
        &mut length,
    );
    let mut out = String::with_capacity(text.len() + 32 * parts.len());
    let mut copied = 0;
    for part in parts {
        out.push_str(&text[copied..part.range.start]);
        // Tokens and `:name:` are ASCII: bytes are characters.
        let grown = length + part.token.len() - part.range.len();
        if part.optional && grown > max {
            out.push_str(&text[part.range.clone()]);
        } else {
            if part.optional {
                length = grown;
            }
            out.push_str(&part.token);
        }
        copied = part.range.end;
    }
    out.push_str(&text[copied..]);
    out
}

/// The name saved when the field's text goes from `before`'s plain form to `text`: the
/// emoji of `before` the edit did not touch keep their tokens (pins), any other `:name:` is
/// `names`' by position ([`EmojiNames::lookup`]); anything else stays text. No length check:
/// the field does that on the result.
#[must_use]
pub fn stored(before: &str, text: &str, names: &EmojiNames) -> String {
    let (shown, pins) = plain_with_pins(before);
    let (from, to, inserted) = edit_range(&shown, text);
    let pins = move_pins(&pins, from, to, inserted);
    from_plain(
        text,
        &pins,
        |name, nth| names.lookup(name, nth).map(str::to_owned),
        |_, _| None,
        usize::MAX,
    )
}

/// The name saved when `emoji` goes into the field's text at `at` (bytes of `stored`'s plain
/// form; empty to insert): its text ([`text`]) replaces that range, and a custom emoji is
/// pinned there, so it keeps its own id beside another of the same name. `names` learns it.
#[must_use]
pub fn insert(stored: &str, names: &EmojiNames, at: Range<usize>, emoji: &EmojiRef) -> String {
    let (shown, pins) = plain_with_pins(stored);
    let inserted = text(emoji);
    let mut new = String::with_capacity(shown.len() + inserted.len());
    new.push_str(&shown[..at.start]);
    new.push_str(&inserted);
    new.push_str(&shown[at.end..]);
    let mut pins = move_pins(&pins, at.start, at.end, inserted.len());
    if matches!(emoji, EmojiRef::Custom { .. }) {
        pins.push(Pin {
            range: at.start..at.start + inserted.len(),
            token: token(emoji),
        });
    }
    let mut names = names.clone();
    names.insert(emoji);
    from_plain(
        &new,
        &pins,
        |name, nth| names.lookup(name, nth).map(str::to_owned),
        |_, _| None,
        usize::MAX,
    )
}

/// Where a name field's emoji are usable: the channel itself, else (a new channel) the
/// first channel of the community (`emojiContextChannelId`), else anywhere.
#[must_use]
pub fn place(app: &App, channel: Option<Snowflake>, guild: Option<Snowflake>) -> Place {
    if let Some(channel) = channel {
        return Place::Channel(channel);
    }
    guild
        .and_then(|guild| {
            app.channels
                .by_id
                .values()
                .filter(|channel| channel.guild_id == Some(guild))
                .map(|channel| channel.id)
                .min()
        })
        .map_or(Place::Anywhere, Place::Channel)
}

/// Each name's token among `guild`'s custom emoji; when several share a name, the lowest id
/// (the oldest) wins (`channelNameGuildEmojiByName`).
#[must_use]
pub fn guild_emoji_tokens(app: &App, guild: Snowflake) -> BTreeMap<String, String> {
    let mut lowest: BTreeMap<String, fluxer_proto::GuildEmoji> = BTreeMap::new();
    for emoji in crate::chat::autocomplete::guild_emojis(&app.guilds, &app.chat.expressions, guild)
    {
        match lowest.get(&emoji.name) {
            Some(known) if known.id <= emoji.id => {}
            _ => {
                lowest.insert(emoji.name.clone(), emoji);
            }
        }
    }
    lowest
        .into_iter()
        .map(|(name, emoji)| {
            let token = token(&EmojiRef::Custom {
                id: emoji.id,
                name: emoji.name,
                animated: emoji.animated,
            });
            (name, token)
        })
        .collect()
}

/// `name` (as stored) as it is saved: each `:name:` left as text that names one of `guild`'s
/// custom emoji, exactly ([`guild_emoji_tokens`]), becomes its token, as long as the name
/// stays within [`MAX_CHARS`]; tokens and anything else stay as they are.
#[must_use]
pub fn resolve(app: &App, guild: Option<Snowflake>, name: &str) -> String {
    let Some(guild) = guild else {
        return name.to_owned();
    };
    if !name.contains(':') {
        return name.to_owned();
    }
    let tokens = guild_emoji_tokens(app, guild);
    from_plain(
        name,
        &[],
        |_, _| None,
        |shortcode, _| tokens.get(shortcode).cloned(),
        MAX_CHARS,
    )
}

/// Before "Create channel" (or "Create category") submits and before the channel settings'
/// Overview saves a changed name: the name's typed `:name:`s that name one of the channel's
/// community's custom emoji become their tokens ([`resolve`]). A settings name the user has
/// not changed is left as it is.
pub(crate) fn resolve_before_submit(app: &mut App, event: &crate::CoreEvent) {
    use crate::admin::{AdminAction, FormAction};
    use crate::{ChannelCreateAction, CoreEvent, UserAction};
    match event {
        CoreEvent::User(UserAction::ChannelCreate(ChannelCreateAction::Submit)) => {
            let Some(form) = app.channel_create.modal.as_ref() else {
                return;
            };
            let name = resolve(app, Some(form.guild_id), &form.name);
            if let Some(form) = app.channel_create.modal.as_mut()
                && form.name != name
            {
                form.name = name;
            }
        }
        CoreEvent::User(UserAction::Admin(AdminAction::Form(FormAction::Save))) => {
            let Some(settings) = app.admin.channel_settings.as_ref() else {
                return;
            };
            let form = &settings.overview;
            if settings.tab != crate::admin::channel::ChannelTab::Overview
                || form.saving
                || form.draft.name == form.server.name
            {
                return;
            }
            let guild = app
                .channels
                .by_id
                .get(&settings.channel_id)
                .and_then(|channel| channel.guild_id);
            let name = resolve(app, guild, &form.draft.name);
            if let Some(settings) = app.admin.channel_settings.as_mut() {
                settings.overview.draft.name = name;
            }
        }
        _ => {}
    }
}

/// `name` cut to `max` characters, never inside a custom emoji token: a token the cut would
/// split is dropped whole, so a name is never left with half a `<:name:id>`.
#[must_use]
pub fn truncate(name: &str, max: usize) -> String {
    let Some((mut cut, _)) = name.char_indices().nth(max) else {
        return name.to_owned();
    };
    if let Some(token) = custom_emoji(name)
        .into_iter()
        .find(|token| token.range.start < cut && cut < token.range.end)
    {
        cut = token.range.start;
    }
    name[..cut].to_owned()
}

/// Whether `name` is no longer than a channel name may be ([`MAX_CHARS`]).
#[must_use]
pub fn fits(name: &str) -> bool {
    name.chars().count() <= MAX_CHARS
}

/// The field's `value` (its text, the plain form) with `emoji` added at its end ([`text`]):
/// the name field's emoji button (the field's cursor is not known outside it, so the emoji
/// goes after the text typed).
#[must_use]
pub fn append(value: &str, emoji: &EmojiRef) -> String {
    format!("{value}{}", text(emoji))
}

/// The `:query` being typed at the end of `value` (the field's cursor): `:` and 2 to 32 of
/// `[A-Za-z0-9_]`, at the start or after anything but those, `:` and `<`, so that neither a
/// finished `:name:` nor the inside of a token is a query (`findChannelNameEmojiQuery`;
/// unlike the composer's, a query may follow a `-`, as text channel names have no spaces).
/// The query and the byte range a pick replaces.
#[must_use]
pub fn emoji_query(value: &str) -> Option<(String, Range<usize>)> {
    let is_name = |c: char| c.is_ascii_alphanumeric() || c == '_';
    let query_len = value.chars().rev().take_while(|c| is_name(*c)).count();
    if !NAME_LEN.contains(&query_len) {
        return None;
    }
    // ASCII only: the query's length in bytes is its length in characters.
    let colon = value.len().checked_sub(query_len + 1)?;
    if value.as_bytes()[colon] != b':' {
        return None;
    }
    let before = value[..colon].chars().next_back();
    if before.is_some_and(|c| is_name(c) || c == ':' || c == '<') {
        return None;
    }
    Some((value[colon + 1..].to_owned(), colon..value.len()))
}

/// The field's `value` (its text) with the `:query` at its end ([`emoji_query`]) replaced by
/// `emoji` ([`text`]: a custom emoji's `:name:`); `None` when nothing is being completed.
#[must_use]
pub fn complete(value: &str, emoji: &EmojiRef) -> Option<String> {
    let (_, range) = emoji_query(value)?;
    let mut out = String::with_capacity(value.len() + 32);
    out.push_str(&value[..range.start]);
    out.push_str(&text(emoji));
    out.push_str(&value[range.end..]);
    Some(out)
}

#[cfg(test)]
mod tests {
    use super::*;

    const PARTY: u64 = 1_234_567_890_123_456_789;

    #[test]
    fn static_and_animated_tokens_are_found() {
        let name = format!("<:wave:{PARTY}> hello <a:party_parrot:42>");
        let found = custom_emoji(&name);
        assert_eq!(found.len(), 2);
        assert_eq!(found[0].name, "wave");
        assert_eq!(found[0].id, Snowflake(PARTY));
        assert!(!found[0].animated);
        assert_eq!(&name[found[0].range.clone()], format!("<:wave:{PARTY}>"));
        assert_eq!(found[1].name, "party_parrot");
        assert_eq!(found[1].id, Snowflake(42));
        assert!(found[1].animated);
        assert_eq!(found[1].range.end, name.len());
    }

    #[test]
    fn malformed_tokens_stay_text() {
        for name in [
            "<:a:12>",                       // name too short
            "<:wave:012>",                   // leading zero
            "<:wave:>",                      // no id
            "<:wave:12",                     // unclosed
            "<b:wave:12>",                   // not `a`
            "<:wa-ve:12>",                   // not a name character
            "<:wave:123456789012345678901>", // 21 digits
            "<:wave:99999999999999999999>",  // past u64
            ":wave:",
            "<#123>",
            &format!("<:{}:12>", "x".repeat(33)),
        ] {
            assert!(custom_emoji(name).is_empty(), "{name}");
            assert_eq!(plain(name), name);
        }
        // A broken start does not hide a good token after it.
        let found = custom_emoji("<<:ok:7>");
        assert_eq!(found.len(), 1);
        assert_eq!(found[0].range, 1..8);
    }

    #[test]
    fn plain_text_shows_the_names() {
        assert_eq!(
            plain(&format!("🎮 <a:party:{PARTY}>-room <:x1:5>")),
            "🎮 :party:-room :x1:"
        );
        assert!(matches!(plain("general"), Cow::Borrowed("general")));
        assert!(matches!(plain("a < b"), Cow::Borrowed("a < b")));
    }

    #[test]
    fn picks_become_tokens() {
        let custom = EmojiRef::Custom {
            id: Snowflake(PARTY),
            name: "party".to_owned(),
            animated: true,
        };
        assert_eq!(token(&custom), format!("<a:party:{PARTY}>"));
        assert_eq!(
            token(&EmojiRef::Custom {
                id: Snowflake(9),
                name: "wave".to_owned(),
                animated: false,
            }),
            "<:wave:9>"
        );
        assert_eq!(token(&EmojiRef::Unicode("🎉".to_owned())), "🎉");
        // The field's text gets the `:name:`; a Unicode emoji its characters.
        assert_eq!(append("lobby ", &custom), "lobby :party:");
        assert_eq!(text(&custom), ":party:");
        assert_eq!(text(&EmojiRef::Unicode("🎉".to_owned())), "🎉");
    }

    #[test]
    fn a_typed_query_completes_to_the_name() {
        let wave = EmojiRef::Custom {
            id: Snowflake(9),
            name: "wave".to_owned(),
            animated: false,
        };
        assert_eq!(
            emoji_query("hello :wa").map(|(q, _)| q),
            Some("wa".to_owned())
        );
        assert_eq!(
            complete("hello :wa", &wave),
            Some("hello :wave:".to_owned())
        );
        assert_eq!(complete(":wa", &wave), Some(":wave:".to_owned()));
        // Nothing typed to complete.
        assert_eq!(complete("hello", &wave), None);
        assert_eq!(emoji_query("hello :"), None);
        assert_eq!(emoji_query("wa"), None);
        // After a dash (a text channel's space), not inside a word, a token or `:name:`.
        assert_eq!(
            complete("lobby-:wa", &wave),
            Some("lobby-:wave:".to_owned())
        );
        assert_eq!(emoji_query("lobby:wa"), None);
        assert_eq!(emoji_query("<:wa"), None);
        assert_eq!(emoji_query(":wave::wa"), None);
        assert_eq!(emoji_query(&format!(":{}", "w".repeat(33))), None);
    }

    #[test]
    fn a_cut_never_splits_a_token() {
        let token = "<:wave:9>";
        // The cut falls inside the token: the whole token goes.
        let name = format!("{}{token}", "a".repeat(95));
        assert_eq!(truncate(&name, MAX_CHARS), "a".repeat(95));
        // The token ends exactly at the limit: it stays.
        let name = format!("{}{token}x", "a".repeat(91));
        assert_eq!(
            truncate(&name, MAX_CHARS),
            format!("{}{token}", "a".repeat(91))
        );
        // Short names and plain text are cut by characters.
        assert_eq!(truncate("lobby", MAX_CHARS), "lobby");
        assert_eq!(truncate(&"é".repeat(120), MAX_CHARS), "é".repeat(100));
        assert!(fits(&"a".repeat(100)));
        assert!(!fits(&"a".repeat(101)));
    }

    fn custom(name: &str, id: u64, animated: bool) -> EmojiRef {
        EmojiRef::Custom {
            id: Snowflake(id),
            name: name.to_owned(),
            animated,
        }
    }

    /// The name saved for `text` typed over `before`, knowing `before`'s emoji.
    fn edit(before: &str, text: &str) -> String {
        stored(before, text, &EmojiNames::of(before))
    }

    #[test]
    fn the_plain_form_round_trips_to_the_tokens() {
        let name = format!("General Zod <a:PlantRub:{PARTY}> 🎮 <:x1:5>-room");
        let shown = plain(&name);
        assert_eq!(shown, "General Zod :PlantRub: 🎮 :x1:-room");
        assert_eq!(edit(&name, &shown), name);
        // Edited around the emoji, they keep their tokens.
        assert_eq!(
            edit(&name, "General Zod! :PlantRub: 🎮 :x1:-room"),
            format!("General Zod! <a:PlantRub:{PARTY}> 🎮 <:x1:5>-room")
        );
        let (text, pins) = plain_with_pins(&name);
        assert_eq!(text, shown);
        assert_eq!(&text[pins[0].range.clone()], ":PlantRub:");
        assert_eq!(pins[1].token, "<:x1:5>");
    }

    #[test]
    fn a_name_with_no_tokens_is_unchanged() {
        for name in [
            "general",
            "🎉 party-time",
            ":word: stays",
            "a < b: c",
            "<:wave:>",
        ] {
            assert!(EmojiNames::of(name).is_empty(), "{name}");
            assert_eq!(edit(name, name), name);
            assert_eq!(plain(name), name);
        }
    }

    #[test]
    fn same_named_emoji_keep_their_own_ids() {
        let name = "<:ab:1> <:ab:2>";
        // Untouched, or edited elsewhere: saved back as it was.
        assert_eq!(edit(name, ":ab: :ab:"), name);
        assert_eq!(edit(name, ":ab: x :ab:"), "<:ab:1> x <:ab:2>");
        assert_eq!(edit(name, "go :ab: :ab:"), "go <:ab:1> <:ab:2>");
        // The first deleted: the second keeps its id.
        assert_eq!(edit(name, " :ab:"), " <:ab:2>");
        // Typed again where it was: knowing only the one left, that one; knowing the name
        // the field opened with, by position, the first token of `a` again.
        assert_eq!(edit(" <:ab:2>", ":ab: :ab:"), "<:ab:2> <:ab:2>");
        let names = EmojiNames::of(name);
        assert_eq!(stored(" <:ab:2>", ":ab: :ab:", &names), "<:ab:1> <:ab:2>");
        // Past the known ones: the last.
        assert_eq!(names.lookup("ab", 5), Some("<:ab:2>"));
        // Two picks of the same name keep both ids: each is pinned where it went.
        let mut names = EmojiNames::default();
        names.insert(&custom("wave", 9, false));
        names.insert(&custom("wave", 11, true));
        assert_eq!(names.lookup("wave", 0), Some("<:wave:9>"));
        assert_eq!(names.lookup("wave", 1), Some("<a:wave:11>"));
        let both = insert("", &EmojiNames::default(), 0..0, &custom("wave", 9, false));
        let both = insert(
            &both,
            &EmojiNames::of(&both),
            6..6,
            &custom("wave", 11, true),
        );
        assert_eq!(both, "<:wave:9><a:wave:11>");
        // An emoji picked before them keeps theirs too.
        let names = EmojiNames::of(&both);
        assert_eq!(
            insert(&both, &names, 0..0, &custom("wave", 12, false)),
            "<:wave:12><:wave:9><a:wave:11>"
        );
        // A Unicode pick has no name to know.
        let mut names = names;
        names.insert(&EmojiRef::Unicode("🎉".to_owned()));
        assert_eq!(stored("", "🎉", &names), "🎉");
    }

    #[test]
    fn an_unknown_or_literal_name_stays_text() {
        let names = EmojiNames::of("<:wave:9>");
        // `:word:` with no emoji of that name, and broken forms, stay as typed.
        assert_eq!(
            stored("", ":word: :wave: :a: :wa ve: ::wave::", &names),
            ":word: <:wave:9> :a: :wa ve: :<:wave:9>:"
        );
        // The closing colon of an unknown name may open a known one.
        assert_eq!(stored("", ":nope:wave:", &names), ":nope<:wave:9>");
        // A token pasted in is kept as it is, its inside untouched.
        assert_eq!(
            stored("", "<:other:12> :wave:", &names),
            "<:other:12> <:wave:9>"
        );
    }

    #[test]
    fn edits_move_the_pins() {
        assert_eq!(edit_range("abc", "abXc"), (2, 2, 1));
        assert_eq!(edit_range("aé:a:", "é:a:"), (0, 1, 0));
        assert_eq!(edit_range("aa", "aaa"), (2, 2, 1));
        let pins = vec![
            Pin {
                range: 0..3,
                token: "<:ab:1>".to_owned(),
            },
            Pin {
                range: 5..9,
                token: "<:cd:2>".to_owned(),
            },
        ];
        // An insert between them moves the second only.
        let moved = move_pins(&pins, 4, 4, 2);
        assert_eq!(moved[0].range, 0..3);
        assert_eq!(moved[1].range, 7..11);
        // An edit inside the first drops it.
        assert_eq!(move_pins(&pins, 1, 2, 0).len(), 1);
    }

    #[test]
    fn a_resolved_name_never_passes_the_limit() {
        let token = "<:wave:9>";
        let lookup = |name: &str, _: usize| (name == "wave").then(|| token.to_owned());
        // 91 + `:wave:` (6) = 97 characters; as the token, 100: it fits.
        let text = format!("{}:wave:", "a".repeat(91));
        assert_eq!(
            from_plain(&text, &[], |_, _| None, lookup, MAX_CHARS),
            format!("{}{token}", "a".repeat(91))
        );
        // One more letter and the token would pass 100: the `:wave:` stays text.
        let text = format!("{}:wave:", "a".repeat(92));
        assert_eq!(from_plain(&text, &[], |_, _| None, lookup, MAX_CHARS), text);
        // A known token is always used (the field checks the limit).
        assert_eq!(
            from_plain(&text, &[], lookup, |_, _| None, MAX_CHARS),
            format!("{}{token}", "a".repeat(92))
        );
    }
}
