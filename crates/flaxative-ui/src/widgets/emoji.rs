//! Emoji as images: Twemoji SVGs for Unicode emoji, WebP (animated or not) for a guild's
//! custom emoji (Text chat spec §7), and the emoji context the Markdown parser needs to turn
//! `:name:` and Unicode emoji into emoji nodes.
//!
//! ```text
//! let images = EmojiImages { images: &media.images, endpoints: &endpoints, elapsed, animate };
//! emoji::view(&EmojiRef::Unicode("👍".into()), INLINE_SIZE, &images, animate)  // in `view`
//! emoji::url(&emoji, &endpoints, INLINE_SIZE, animate)                         // to request
//! ```
//!
//! Until its image has loaded, a Unicode emoji is drawn as the system font's glyph in the
//! same box, so the text around it never moves; a custom emoji leaves its box empty.

use std::collections::{HashMap, HashSet};
use std::fmt::Write as _;
use std::sync::OnceLock;
use std::time::Duration;

use flaxative_core::media_urls::{
    CUSTOM_EMOJI_ENLARGED_IMAGE_RUNG, CUSTOM_EMOJI_IMAGE_RUNG, custom_emoji, twemoji,
};
use fluxer_markdown_parser::EmojiContext;
use fluxer_proto::{Endpoints, Snowflake};
use iced::widget::{Space, container, image, svg, text};
use iced::{ContentFit, Element, Length, alignment};
use url::Url;

use crate::images::Images;
use crate::theme::Theme;

/// `--emoji-size-emoji`: 1.5 em of the 16 px message text.
pub const INLINE_SIZE: f32 = 24.0;
/// `--emoji-size-jumbo-emoji`: 3 rem.
pub const JUMBO_SIZE: f32 = 48.0;
/// `--markup-inline-emoji-baseline-shift`: `vertical-align: -0.4em` of the 16 px text, how far
/// the bottom of an emoji sits under the baseline.
pub const BASELINE_SHIFT: f32 = 6.4;

/// An emoji to draw.
#[derive(Clone, Debug, PartialEq, Eq, Hash)]
pub enum EmojiRef {
    /// A Unicode emoji, as text (with its FE0F and skin tone, if any).
    Unicode(String),
    /// A custom emoji of a guild.
    Custom {
        id: Snowflake,
        name: String,
        animated: bool,
    },
}

/// Where emoji images come from: the loaded images, the instance's endpoints (for the
/// URLs) and the animation clock.
#[derive(Clone, Copy, Debug)]
pub struct EmojiImages<'a> {
    pub images: &'a Images,
    pub endpoints: &'a Endpoints,
    /// Time since the shell started, for the frame of an animated emoji.
    pub elapsed: Duration,
    /// Animated custom emoji in names play ([`emoji_text`](super::emoji_text): channel
    /// names, "Play animated emoji"); what else draws from these images says itself whether
    /// its emoji play.
    pub animate: bool,
}

/// The URL of `emoji` drawn at `size`: the Twemoji SVG, or the custom emoji's WebP at the
/// message rung (128) or, above the inline size, the enlarged one (240); the animated
/// variant when `animate` and the emoji is animated (`EmojiDetector.ts:getEmojiRenderUrl`).
#[must_use]
pub fn url(emoji: &EmojiRef, endpoints: &Endpoints, size: f32, animate: bool) -> Option<Url> {
    url_at(emoji, endpoints, rung(size), animate)
}

/// The rung a custom emoji drawn at `size` is asked for at ([`url`]).
#[must_use]
pub fn rung(size: f32) -> u16 {
    if size > INLINE_SIZE {
        CUSTOM_EMOJI_ENLARGED_IMAGE_RUNG
    } else {
        CUSTOM_EMOJI_IMAGE_RUNG
    }
}

/// As [`url`], with a custom emoji asked for at `rung` pixels whatever its size on screen:
/// the expression picker asks for 48 (`EMOJI_PICKER_CUSTOM_EMOJI_SIZE`), not the 240 of
/// enlarged emoji (#619).
#[must_use]
pub fn url_at(emoji: &EmojiRef, endpoints: &Endpoints, rung: u16, animate: bool) -> Option<Url> {
    match emoji {
        EmojiRef::Unicode(surrogates) => twemoji(endpoints, surrogates),
        EmojiRef::Custom { id, animated, .. } => {
            custom_emoji(endpoints, *id, *animated && animate, rung)
        }
    }
}

/// The URLs to request for `emoji`: the still image always, the animated one too while it
/// is to animate (the still shows until it has loaded).
#[must_use]
pub fn wanted(emoji: &EmojiRef, endpoints: &Endpoints, size: f32, animate: bool) -> Vec<Url> {
    let mut urls: Vec<Url> = url(emoji, endpoints, size, false).into_iter().collect();
    if animate
        && matches!(emoji, EmojiRef::Custom { animated: true, .. })
        && let Some(animated) = url(emoji, endpoints, size, true)
    {
        urls.push(animated);
    }
    urls
}

/// `emoji` in a `size` × `size` box: its image once loaded (the animation's current frame
/// when `animate`), else the system glyph (Unicode) or nothing (custom).
pub fn view<'a, M: 'a>(
    emoji: &EmojiRef,
    size: f32,
    images: &EmojiImages<'_>,
    animate: bool,
) -> Element<'a, M, Theme> {
    view_from(emoji, size, size, images, animate)
}

/// [`view`] `size` large from the images of an emoji drawn `source` large: a tooltip's
/// emoji shows the picture its pill already loaded (`ReactionTooltip.tsx`,
/// `hoveredEmojiUrl`).
pub fn view_from<'a, M: 'a>(
    emoji: &EmojiRef,
    size: f32,
    source: f32,
    images: &EmojiImages<'_>,
    animate: bool,
) -> Element<'a, M, Theme> {
    view_at(emoji, size, rung(source), images, animate)
}

/// [`view`] from the images of a custom emoji asked for at `rung` ([`url_at`]).
pub fn view_at<'a, M: 'a>(
    emoji: &EmojiRef,
    size: f32,
    rung: u16,
    images: &EmojiImages<'_>,
    animate: bool,
) -> Element<'a, M, Theme> {
    let boxed = |content: Element<'a, M, Theme>| -> Element<'a, M, Theme> {
        container(content)
            .width(size)
            .height(size)
            .align_x(alignment::Horizontal::Center)
            .align_y(alignment::Vertical::Center)
            .into()
    };
    match emoji {
        EmojiRef::Unicode(surrogates) => {
            if let Some(handle) = url_at(emoji, images.endpoints, rung, false)
                .and_then(|url| images.images.svg(&url).cloned())
            {
                return svg(handle)
                    .width(size)
                    .height(size)
                    .content_fit(ContentFit::Contain)
                    .into();
            }
            // `.emoji:not(img)`: the glyph at the box's size, one line high.
            boxed(
                text(surrogates.clone())
                    .size(size * GLYPH_SCALE)
                    .line_height(iced::widget::text::LineHeight::Absolute(iced::Pixels(size)))
                    .into(),
            )
        }
        EmojiRef::Custom { .. } => {
            let animated = url_at(emoji, images.endpoints, rung, true)
                .filter(|_| animate)
                .and_then(|url| images.images.picture(&url))
                .map(|picture| picture.frame_at(images.elapsed).clone());
            let handle = animated.or_else(|| {
                url_at(emoji, images.endpoints, rung, false)
                    .and_then(|url| images.images.get(&url).cloned())
            });
            match handle {
                Some(handle) => image(handle)
                    .width(size)
                    .height(size)
                    .content_fit(ContentFit::Contain)
                    .into(),
                None => Space::new().width(size).height(Length::Fixed(size)).into(),
            }
        }
    }
}

/// The system emoji font draws its glyphs a little larger than the em box; this keeps the
/// fallback glyph inside the image's box.
const GLYPH_SCALE: f32 = 0.85;

/// `PLAINTEXT_SYMBOLS` of `MarkdownParserWasm.ts`: emoji that stay text.
const PLAINTEXT_SYMBOLS: [&str; 6] = ["™", "™️", "©", "©️", "®", "®️"];
/// `SPECIAL_SHORTCODES`: shortcodes the parser turns into these symbols itself.
const SPECIAL_SHORTCODES: [&str; 3] = ["tm", "copyright", "registered"];
/// `HAIR_COMPONENT_NAMES` of `UnicodeEmojis.ts`.
const HAIR_COMPONENTS: [(&str, &str); 4] = [
    ("\u{1F9B0}", "red_hair"),
    ("\u{1F9B1}", "curly_hair"),
    ("\u{1F9B3}", "white_hair"),
    ("\u{1F9B2}", "bald"),
];
/// `SKIN_TONE_SURROGATES`.
const SKIN_TONES: [&str; 5] = [
    "\u{1F3FB}",
    "\u{1F3FC}",
    "\u{1F3FD}",
    "\u{1F3FE}",
    "\u{1F3FF}",
];
const EYE_IN_SPEECH_BUBBLE_FULLY_QUALIFIED: &str = "\u{1F441}\u{FE0F}\u{200D}\u{1F5E8}\u{FE0F}";

/// Every spelling `matchEmojiSurrogates` finds, with the name it reports: the index of
/// `UnicodeEmojis.ts:buildEmojiIndex` (`surrogateToName`).
struct SurrogateIndex {
    names: HashMap<String, String>,
    /// Characters a spelling can start with.
    starts: HashSet<char>,
    /// The longest spelling, in characters.
    longest: usize,
}

fn canonical(surrogates: &str) -> String {
    surrogates.chars().filter(|&c| c != '\u{FE0F}').collect()
}

fn surrogate_index() -> &'static SurrogateIndex {
    static INDEX: OnceLock<SurrogateIndex> = OnceLock::new();
    INDEX.get_or_init(|| {
        let mut names: HashMap<String, String> = HashMap::new();
        let mut canonical_names: HashMap<String, String> = HashMap::new();
        let mut add = |names: &mut HashMap<String, String>, spelling: &str, name: &str| {
            names.insert(spelling.to_owned(), name.to_owned());
            canonical_names.insert(canonical(spelling), name.to_owned());
        };
        for emoji in flaxative_emoji::dataset().all() {
            add(&mut names, &emoji.surrogates, emoji.name());
            // `skinTonesByName`: one entry per name and tone; the last name wins.
            let last = emoji.names.last().map_or("", String::as_str);
            for (tone, skin) in emoji.skins.iter().enumerate() {
                if tone < SKIN_TONES.len() {
                    add(
                        &mut names,
                        &skin.surrogates,
                        &format!("{last}::skin-tone-{}", tone + 1),
                    );
                } else if let Some(first) = skin.names.first() {
                    add(&mut names, &skin.surrogates, first);
                }
            }
        }
        for (tone, modifier) in SKIN_TONES.iter().enumerate() {
            add(&mut names, modifier, &format!("skin-tone-{}", tone + 1));
        }
        for (surrogate, name) in HAIR_COMPONENTS {
            add(&mut names, surrogate, name);
        }
        // Keycaps without FE0F, and the fully qualified eye in speech bubble.
        let aliases: Vec<String> = names
            .keys()
            .filter(|spelling| spelling.contains('\u{20E3}'))
            .map(|spelling| canonical(spelling))
            .chain(std::iter::once(
                EYE_IN_SPEECH_BUBBLE_FULLY_QUALIFIED.to_owned(),
            ))
            .collect();
        for alias in aliases {
            if let Some(name) = canonical_names.get(&canonical(&alias)) {
                names.insert(alias, name.clone());
            }
        }
        let starts = names.keys().filter_map(|s| s.chars().next()).collect();
        let longest = names.keys().map(|s| s.chars().count()).max().unwrap_or(0);
        SurrogateIndex {
            names,
            starts,
            longest,
        }
    })
}

fn is_regional_indicator(c: char) -> bool {
    ('\u{1F1E6}'..='\u{1F1FF}').contains(&c)
}

/// One emoji found in a text: byte range and name.
struct Found {
    start: usize,
    end: usize,
    name: Option<String>,
}

/// `matchEmojiSurrogates`: at each position the longest known spelling (a pair of regional
/// indicators first), left to right without overlaps. An unknown pair of regional
/// indicators is reported as its two halves.
fn match_surrogates(text: &str) -> Vec<Found> {
    let index = surrogate_index();
    let mut found = Vec::new();
    let chars: Vec<(usize, char)> = text.char_indices().collect();
    let byte_at = |i: usize| chars.get(i).map_or(text.len(), |(b, _)| *b);
    let mut i = 0;
    while i < chars.len() {
        let c = chars[i].1;
        if is_regional_indicator(c)
            && chars
                .get(i + 1)
                .is_some_and(|(_, c)| is_regional_indicator(*c))
        {
            let (start, end) = (byte_at(i), byte_at(i + 2));
            match index.names.get(&text[start..end]) {
                Some(name) => found.push(Found {
                    start,
                    end,
                    name: Some(name.clone()),
                }),
                None => {
                    let middle = byte_at(i + 1);
                    for (s, e) in [(start, middle), (middle, end)] {
                        found.push(Found {
                            start: s,
                            end: e,
                            name: index.names.get(&text[s..e]).cloned(),
                        });
                    }
                }
            }
            i += 2;
            continue;
        }
        if !index.starts.contains(&c) {
            i += 1;
            continue;
        }
        let longest = index.longest.min(chars.len() - i);
        let hit = (1..=longest).rev().find_map(|len| {
            let (start, end) = (byte_at(i), byte_at(i + len));
            index
                .names
                .get(&text[start..end])
                .map(|name| (len, start, end, name))
        });
        match hit {
            Some((len, start, end, name)) => {
                found.push(Found {
                    start,
                    end,
                    name: Some(name.clone()),
                });
                i += len;
            }
            None => i += 1,
        }
    }
    found
}

/// Whether `c` may appear in a `:shortcode:` the context lists (`[\p{L}\p{N}_-]`).
fn is_shortcode_char(c: char) -> bool {
    c.is_alphanumeric() || c == '_' || c == '-'
}

/// The names of `:name:` shortcodes in `text`, as `/:([\p{L}\p{N}_-]+):/gu` finds them.
fn shortcodes(text: &str) -> Vec<&str> {
    let mut out = Vec::new();
    let mut rest = text;
    let mut offset = 0;
    while let Some(open) = rest.find(':') {
        let after = &rest[open + 1..];
        let len = after
            .char_indices()
            .find(|(_, c)| !is_shortcode_char(*c))
            .map_or(after.len(), |(i, _)| i);
        if len > 0 && after[len..].starts_with(':') {
            out.push(&text[offset + open + 1..offset + open + 1 + len]);
            let consumed = open + 1 + len + 1;
            offset += consumed;
            rest = &rest[consumed..];
        } else {
            offset += open + 1;
            rest = &rest[open + 1..];
        }
    }
    out
}

/// The byte ranges of the Unicode emoji in `text` that a message draws as images: what
/// [`parser_context`] lists as `S` entries (the known spellings, longest first, without the
/// plain-text symbols ™ © ®). Names (channels, threads, guilds, DMs) use it
/// ([`emoji_text`](super::emoji_text)), so they draw the emoji messages draw.
#[must_use]
pub fn unicode_ranges(text: &str) -> Vec<std::ops::Range<usize>> {
    if text.is_ascii() {
        return Vec::new();
    }
    match_surrogates(text)
        .into_iter()
        .filter(|found| {
            !PLAINTEXT_SYMBOLS.contains(&&text[found.start..found.end])
                && found.name.as_deref().is_some_and(|name| !name.is_empty())
        })
        .map(|found| found.start..found.end)
        .collect()
}

/// The emoji context of `MarkdownParserWasm.ts:buildEmojiContext` for `input`: where its
/// Unicode emoji are (`S`), and the emoji its shortcodes name, plain (`C`) and in each skin
/// tone (`K`), all from `flaxative-emoji`'s dataset.
#[must_use]
pub fn parser_context(input: &str) -> EmojiContext {
    let mut context = String::new();
    for found in match_surrogates(input) {
        let candidate = &input[found.start..found.end];
        if PLAINTEXT_SYMBOLS.contains(&candidate) {
            continue;
        }
        let Some(name) = found.name.filter(|name| !name.is_empty()) else {
            continue;
        };
        let _ = writeln!(
            context,
            "S\t{}\t{}\t{candidate}\t{name}\t{}",
            found.start,
            candidate.len(),
            flaxative_emoji::twemoji_codepoints(candidate)
        );
    }
    let mut seen = HashSet::new();
    let dataset = flaxative_emoji::dataset();
    for name in shortcodes(input) {
        if SPECIAL_SHORTCODES.contains(&name) || !seen.insert(name) {
            continue;
        }
        // `shortcodeNameToEmoji`: names only, not the keyword aliases `by_name` also knows.
        let Some(emoji) = dataset
            .by_name(name)
            .filter(|emoji| emoji.names.iter().any(|n| n == name))
        else {
            continue;
        };
        let _ = writeln!(
            context,
            "C\t{name}\t{}\t{}",
            emoji.surrogates,
            flaxative_emoji::twemoji_codepoints(&emoji.surrogates)
        );
        if let Some(variants) = emoji.diversity() {
            for (tone, surrogates) in variants.iter().enumerate() {
                let _ = writeln!(
                    context,
                    "K\t{name}\t{}\t{surrogates}\t{}",
                    tone + 1,
                    flaxative_emoji::twemoji_codepoints(surrogates)
                );
            }
        }
    }
    EmojiContext::parse(&context)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn shortcodes_are_found_like_the_regex() {
        assert_eq!(shortcodes(":a: :b:c: x:y z:"), vec!["a", "b"]);
        assert_eq!(shortcodes("no codes"), Vec::<&str>::new());
        assert_eq!(shortcodes("::x::"), vec!["x"]);
    }

    #[test]
    fn surrogates_match_longest_first() {
        let text = "a 👍🏽 b 🇫🇷 👨‍👩‍👧";
        let found: Vec<&str> = match_surrogates(text)
            .iter()
            .map(|f| &text[f.start..f.end])
            .collect();
        assert_eq!(found, vec!["👍🏽", "🇫🇷", "👨‍👩‍👧"]);
    }
}
