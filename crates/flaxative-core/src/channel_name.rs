//! Custom (and animated) emoji in channel names: the message token `<:name:id>` (static) or
//! `<a:name:id>` (animated), stored verbatim in `channel.name` (the fork's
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

use std::borrow::Cow;
use std::ops::Range;

use fluxer_proto::Snowflake;

use crate::chat::EmojiRef;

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

/// `value` with `emoji` added at its end: the name field's emoji button (the field's
/// cursor is not known outside it, so the emoji goes after the text typed).
#[must_use]
pub fn append(value: &str, emoji: &EmojiRef) -> String {
    format!("{value}{}", token(emoji))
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

/// `value` with the `:query` at its end ([`emoji_query`]) replaced by `emoji`; `None` when
/// nothing is being completed.
#[must_use]
pub fn complete(value: &str, emoji: &EmojiRef) -> Option<String> {
    let (_, range) = emoji_query(value)?;
    let mut out = String::with_capacity(value.len() + 32);
    out.push_str(&value[..range.start]);
    out.push_str(&token(emoji));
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
        assert_eq!(
            append("lobby ", &custom),
            format!("lobby <a:party:{PARTY}>")
        );
    }

    #[test]
    fn a_typed_query_completes_to_the_token() {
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
            Some("hello <:wave:9>".to_owned())
        );
        assert_eq!(complete(":wa", &wave), Some("<:wave:9>".to_owned()));
        // Nothing typed to complete.
        assert_eq!(complete("hello", &wave), None);
        assert_eq!(emoji_query("hello :"), None);
        assert_eq!(emoji_query("wa"), None);
        // After a dash (a text channel's space), not inside a word, a token or `:name:`.
        assert_eq!(
            complete("lobby-:wa", &wave),
            Some("lobby-<:wave:9>".to_owned())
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
}
