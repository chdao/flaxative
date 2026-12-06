//! The jumbo-emoji rule of the original's `feat/messaging/utils/markdown/JumboDetector.ts`.

/// The most emoji a message may have and still be drawn jumbo.
pub const MAX_JUMBO_EMOJI: usize = 30;

/// A top-level node of a parsed message, as far as the jumbo rule cares.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum JumboToken<'a> {
    /// A Unicode or custom emoji node.
    Emoji,
    /// A text node with its content.
    Text(&'a str),
    /// Any other node (mention, link, formatting, …).
    Other,
}

/// Whether a message is only emoji and whitespace, with 1 to 30 emoji. A text node that
/// starts with a `:shortcode:` counts as one emoji, as in the original. The original also
/// never draws jumbo emoji in compact mode; that check is the caller's.
pub fn is_jumbo<'a>(nodes: impl IntoIterator<Item = JumboToken<'a>>) -> bool {
    let mut count = 0usize;
    for node in nodes {
        match node {
            JumboToken::Emoji => {}
            JumboToken::Text(text) if starts_with_shortcode(text) => {}
            JumboToken::Text(text) => {
                if text.trim_matches(is_js_whitespace).is_empty() {
                    continue;
                }
                return false;
            }
            JumboToken::Other => return false,
        }
        count += 1;
        if count > MAX_JUMBO_EMOJI {
            return false;
        }
    }
    count > 0
}

/// JavaScript's `\s` and `String#trim` set: Unicode white space plus the BOM.
fn is_js_whitespace(c: char) -> bool {
    c.is_whitespace() || c == '\u{FEFF}'
}

/// `EMOJI_SHORTCODE_RE` (`^:([^\s:]+(?:::skin-tone-[0-9])?):`) tested on the text: a colon,
/// one or more characters that are neither white space nor a colon, then a colon (the
/// optional skin-tone part never changes whether it matches).
fn starts_with_shortcode(text: &str) -> bool {
    let Some(rest) = text.strip_prefix(':') else {
        return false;
    };
    let end = rest
        .find(|c: char| c == ':' || is_js_whitespace(c))
        .unwrap_or(rest.len());
    end > 0 && rest[end..].starts_with(':')
}
