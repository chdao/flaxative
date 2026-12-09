//! One line of text with its Unicode emoji drawn as images, cut with an ellipsis when it
//! does not fit: the names of channels, threads, forum posts, categories, guilds and DMs
//! (#622). In a channel's name (a channel, thread, forum post or category: the `channel_*`
//! functions) a custom emoji token (`<:name:id>`, `<a:name:id>`) is drawn as its image too
//! ([`flaxative_core::channel_name`]); an animated one plays while [`EmojiImages::animate`]
//! says so ("Play animated emoji"), as in messages. Any other name (a user's, a guild's, a
//! DM's, a role's) shows a token as the text it is, as the web app does: nobody can dress a
//! name up as an emoji only channels may hold.
//!
//! ```text
//! emoji_text::name("✅ s̶e̶a̶r̶c̶h̶ ̶b̶o̶x̶", images.as_ref())
//!     .size(16.0)
//!     .line_height(20.0)
//!     .font(FONT_SANS_MEDIUM)
//! emoji_text::channel_name("<a:party:1> lobby", images.as_ref())   // tokens as images
//! emoji_text::wanted(name, endpoints)               // the Twemoji to request for a name
//! emoji_text::channel_wanted(name, endpoints)       // a channel name's, custom stills too
//! emoji_text::channel_wanted_animated(name, endpoints)  // and its animations
//! ```
//!
//! The original draws these names as plain text (`{channel.name}` in a span with
//! `white-space: nowrap; overflow: hidden; text-overflow: ellipsis`), and the browser draws
//! their emoji in the colour emoji font, an em high. iced's font fallback finds no colour
//! glyphs, so the emoji are drawn the way message content draws them
//! ([`emoji`](super::emoji)): the Twemoji image once loaded, the system glyph until then, in a
//! box of the text's size. The emoji found are those a message finds
//! ([`emoji::unicode_ranges`]). A name wider than the room it is given is cut where the
//! rest no longer fits and ends with "…"; an emoji (custom ones too) is never cut, and
//! neither is a letter from its combining marks (the strike-through U+0336 of `s̶`). Until
//! its image has loaded, a custom emoji leaves its box empty, as in messages.

use std::hash::{Hash, Hasher};
use std::ops::Range;

use flaxative_core::channel_name;
use fluxer_proto::{Endpoints, Snowflake};
use iced::advanced::image::{self as advanced_image, Renderer as _};
use iced::advanced::layout::{self, Layout};
use iced::advanced::svg::{Renderer as _, Svg};
use iced::advanced::text::{self as core_text, Paragraph as _, Renderer as _};
use iced::advanced::widget::{Tree, tree};
use iced::advanced::{Widget, renderer};
use iced::alignment;
use iced::widget::svg::Handle;
use iced::widget::text::{Alignment, LineHeight, Shaping, Style, Wrapping};
use iced::{Color, Element, Font, Length, Pixels, Point, Rectangle, Size, mouse};
use url::Url;

use super::emoji::{self, EmojiImages, EmojiRef};
use super::inline_flow::{InlineFlow, Run};
use crate::theme::Theme;

type Renderer = iced::Renderer;
type Paragraph = <Renderer as core_text::Renderer>::Paragraph;

/// The end of a cut name (`text-overflow: ellipsis`).
pub const ELLIPSIS: &str = "\u{2026}";

/// A colour emoji glyph is a little wider than the em of the text around it (Noto Color
/// Emoji's advance is 1.275 em, Segoe UI Emoji's 1.33); the image's box is 1.2 em, within
/// the line.
const EMOJI_EM: f32 = 1.2;

/// The fallback glyph's size in its box, as [`emoji::view`] draws it.
const GLYPH_SCALE: f32 = 0.85;

/// A piece of a name: text, one Unicode emoji, or one custom emoji.
#[derive(Clone, Debug, PartialEq)]
pub enum Piece {
    Text(String),
    Emoji {
        /// The emoji as text (its glyph until the image has loaded).
        glyph: String,
        /// The loaded Twemoji image.
        image: Option<Handle>,
    },
    /// A custom emoji token (`<:name:id>`, `<a:name:id>`).
    Custom {
        id: Snowflake,
        name: String,
        animated: bool,
        /// The loaded image: the animation's current frame while it plays, else the still.
        image: Option<iced::widget::image::Handle>,
    },
}

impl Piece {
    /// Whether the piece is an emoji's box (Unicode or custom), never cut.
    #[must_use]
    pub fn is_emoji(&self) -> bool {
        !matches!(self, Self::Text(_))
    }

    /// The piece as plain text: a custom emoji is its `:name:`.
    #[must_use]
    pub fn plain(&self) -> std::borrow::Cow<'_, str> {
        match self {
            Self::Text(text) => std::borrow::Cow::Borrowed(text),
            Self::Emoji { glyph, .. } => std::borrow::Cow::Borrowed(glyph),
            Self::Custom { name, .. } => std::borrow::Cow::Owned(format!(":{name}:")),
        }
    }
}

/// A character that ends a bidi paragraph (Unicode bidi class B: line feed, carriage return,
/// the information separators U+001C to U+001E, next line U+0085 and the paragraph separator
/// U+2029).
#[must_use]
pub fn is_paragraph_break(c: char) -> bool {
    matches!(c, '\n' | '\r' | '\u{1C}'..='\u{1E}' | '\u{85}' | '\u{2029}')
}

/// `text` on one line: each paragraph break ([`is_paragraph_break`]) a space.
///
/// A name is one line. cosmic-text 0.15 starts a new line only at `\n` and `\r`; any other
/// paragraph break leaves two bidi paragraphs on one line, and when their directions differ
/// (`"Ada\u{2029}עדה"`) its shaping asserts (`shape.rs:960`) and the panic poisons iced's font
/// system lock, after which every text of the process panics (#1363). The server's nickname
/// check lets these characters through. The vendored cosmic-text no longer asserts
/// (`third_party/cosmic-text/PATCHES.md`, which covers every other text too); a name keeps
/// this rule so it stays one bidi paragraph and one line.
#[must_use]
pub fn one_line(text: &str) -> std::borrow::Cow<'_, str> {
    if text.contains(is_paragraph_break) {
        std::borrow::Cow::Owned(text.replace(is_paragraph_break, " "))
    } else {
        std::borrow::Cow::Borrowed(text)
    }
}

/// `text` cut into text and Unicode emoji pieces, each emoji's image looked up in `images`,
/// on one line ([`one_line`]). A custom emoji token stays text: this is a name that is not a
/// channel's ([`channel_pieces`]).
#[must_use]
pub fn pieces(text: &str, images: Option<&EmojiImages<'_>>) -> Vec<Piece> {
    let text = &*one_line(text);
    let mut pieces = Vec::new();
    unicode_pieces(text, images, &mut pieces);
    if pieces.is_empty() {
        pieces.push(Piece::Text(String::new()));
    }
    pieces
}

/// A channel's name (a channel, thread, forum post or category) cut into pieces: its custom
/// emoji tokens, then the Unicode emoji in the text between them ([`pieces`]).
#[must_use]
pub fn channel_pieces(text: &str, images: Option<&EmojiImages<'_>>) -> Vec<Piece> {
    let text = &*one_line(text);
    let mut pieces = Vec::new();
    let mut at = 0;
    for token in channel_name::custom_emoji(text) {
        unicode_pieces(&text[at..token.range.start], images, &mut pieces);
        let image =
            images.and_then(|images| custom_image(token.id, token.name, token.animated, images));
        pieces.push(Piece::Custom {
            id: token.id,
            name: token.name.to_owned(),
            animated: token.animated,
            image,
        });
        at = token.range.end;
    }
    unicode_pieces(&text[at..], images, &mut pieces);
    if pieces.is_empty() {
        pieces.push(Piece::Text(String::new()));
    }
    pieces
}

/// `first` then `then`, one name: the text at their seam joined into one piece, so a name
/// made of a channel's and another's ([`channel_pieces`], [`pieces`]) is cut as the whole.
#[must_use]
pub fn joined(mut first: Vec<Piece>, then: Vec<Piece>) -> Vec<Piece> {
    for piece in then {
        match (first.last_mut(), piece) {
            (Some(Piece::Text(end)), Piece::Text(text)) => end.push_str(&text),
            (_, piece) => first.push(piece),
        }
    }
    first
}

/// The image a custom emoji in a name draws: the animation's frame now while it plays
/// ([`EmojiImages::animate`]) and has loaded, else the still once loaded. Both at the
/// message rung, so a name shares the pictures messages load.
fn custom_image(
    id: Snowflake,
    name: &str,
    animated: bool,
    images: &EmojiImages<'_>,
) -> Option<iced::widget::image::Handle> {
    let emoji = EmojiRef::Custom {
        id,
        name: name.to_owned(),
        animated,
    };
    let playing = (animated && images.animate)
        .then(|| emoji::url(&emoji, images.endpoints, 0.0, true))
        .flatten()
        .and_then(|url| images.images.picture(&url))
        .map(|picture| picture.frame_at(images.elapsed).clone());
    playing.or_else(|| {
        emoji::url(&emoji, images.endpoints, 0.0, false)
            .and_then(|url| images.images.get(&url).cloned())
    })
}

/// `text`'s text and Unicode emoji pieces, pushed onto `pieces`; nothing for an empty text.
fn unicode_pieces(text: &str, images: Option<&EmojiImages<'_>>, pieces: &mut Vec<Piece>) {
    let mut at = 0;
    for Range { start, end } in emoji::unicode_ranges(text) {
        if start > at {
            pieces.push(Piece::Text(text[at..start].to_owned()));
        }
        let glyph = text[start..end].to_owned();
        let image = images.and_then(|images| {
            let url = emoji::url(
                &EmojiRef::Unicode(glyph.clone()),
                images.endpoints,
                0.0,
                false,
            )?;
            images.images.svg(&url).cloned()
        });
        pieces.push(Piece::Emoji { glyph, image });
        at = end;
    }
    if at < text.len() {
        pieces.push(Piece::Text(text[at..].to_owned()));
    }
}

/// The custom emoji of `text`, as the emoji widget names them.
fn custom_refs(text: &str) -> impl Iterator<Item = EmojiRef> + '_ {
    channel_name::custom_emoji(text)
        .into_iter()
        .map(|token| EmojiRef::Custom {
            id: token.id,
            name: token.name.to_owned(),
            animated: token.animated,
        })
}

/// The images a name's emoji are drawn from ([`name`]), for the screen's image requests:
/// the Twemoji of its Unicode emoji.
#[must_use]
pub fn wanted(text: &str, endpoints: &Endpoints) -> Vec<Url> {
    emoji::unicode_ranges(text)
        .into_iter()
        .filter_map(|range| {
            emoji::url(
                &EmojiRef::Unicode(text[range].to_owned()),
                endpoints,
                0.0,
                false,
            )
        })
        .collect()
}

/// The images a channel's name's emoji are drawn from ([`channel_name`]): the still of each
/// custom emoji and the Twemoji of its Unicode emoji (a token holds none).
#[must_use]
pub fn channel_wanted(text: &str, endpoints: &Endpoints) -> Vec<Url> {
    let mut urls: Vec<Url> = custom_refs(text)
        .filter_map(|emoji| emoji::url(&emoji, endpoints, 0.0, false))
        .collect();
    urls.extend(wanted(text, endpoints));
    urls
}

/// The animations of a channel's name's animated custom emoji, requested while they are to
/// play ("Play animated emoji") and the name is on screen; the still shows until one has
/// loaded.
#[must_use]
pub fn channel_wanted_animated(text: &str, endpoints: &Endpoints) -> Vec<Url> {
    custom_refs(text)
        .filter(|emoji| matches!(emoji, EmojiRef::Custom { animated: true, .. }))
        .filter_map(|emoji| emoji::url(&emoji, endpoints, 0.0, true))
        .collect()
}

/// What of a name is drawn: in order, at `x`, `width` wide.
#[derive(Clone, Debug, PartialEq)]
pub struct Placed {
    pub kind: PlacedKind,
    pub x: f32,
    pub width: f32,
}

#[derive(Clone, Debug, PartialEq)]
pub enum PlacedKind {
    /// Text (a whole text piece, or the start of one, with the ellipsis when cut there).
    Text(String),
    /// The emoji (Unicode or custom) of piece `index`.
    Emoji(usize),
}

/// Where the `pieces` of a name go on a line `room` wide: all of them when they fit, else
/// as many as fit followed by [`ELLIPSIS`] (`text-overflow: ellipsis`). `measure` gives a
/// text's advance, `emoji` an emoji's.
pub fn fit(
    pieces: &[Piece],
    room: f32,
    emoji: f32,
    measure: &mut dyn FnMut(&str) -> f32,
) -> Vec<Placed> {
    let widths: Vec<f32> = pieces
        .iter()
        .map(|piece| match piece {
            Piece::Text(text) => measure(text),
            Piece::Emoji { .. } | Piece::Custom { .. } => emoji,
        })
        .collect();
    let mut placed = Vec::with_capacity(pieces.len() + 1);
    let mut x = 0.0;
    // Half a pixel of slack: a name measured exactly as wide as its room is not cut.
    if widths.iter().sum::<f32>() <= room + 0.5 {
        for (index, (piece, width)) in pieces.iter().zip(&widths).enumerate() {
            let kind = match piece {
                Piece::Text(text) => PlacedKind::Text(text.clone()),
                Piece::Emoji { .. } | Piece::Custom { .. } => PlacedKind::Emoji(index),
            };
            placed.push(Placed {
                kind,
                x,
                width: *width,
            });
            x += width;
        }
        return placed;
    }
    let ellipsis = measure(ELLIPSIS);
    let avail = room - ellipsis;
    let mut cut_text: Option<String> = None;
    for (index, (piece, width)) in pieces.iter().zip(&widths).enumerate() {
        if x + width <= avail {
            let kind = match piece {
                Piece::Text(text) => PlacedKind::Text(text.clone()),
                Piece::Emoji { .. } | Piece::Custom { .. } => PlacedKind::Emoji(index),
            };
            placed.push(Placed {
                kind,
                x,
                width: *width,
            });
            x += width;
            continue;
        }
        if let Piece::Text(text) = piece {
            // The longest start that fits with the ellipsis; the width only grows with it.
            let ends = cut_points(text);
            let cut = |end: usize| format!("{}{ELLIPSIS}", text[..end].trim_end());
            let fits = ends.partition_point(|&end| x + measure(&cut(end)) <= room);
            if fits > 0 {
                cut_text = Some(cut(ends[fits - 1]));
            }
        }
        break;
    }
    match cut_text {
        Some(text) => {
            let width = measure(&text);
            placed.push(Placed {
                kind: PlacedKind::Text(text),
                x,
                width,
            });
        }
        None => {
            // The ellipsis after the last piece shown; a text piece ending in white space
            // loses it, as the cut does.
            if let Some(Placed {
                kind: PlacedKind::Text(text),
                ..
            }) = placed.last()
            {
                let joined = format!("{}{ELLIPSIS}", text.trim_end());
                let last = placed.last_mut().expect("a last piece");
                last.width = measure(&joined);
                last.kind = PlacedKind::Text(joined);
            } else {
                placed.push(Placed {
                    kind: PlacedKind::Text(ELLIPSIS.to_owned()),
                    x,
                    width: ellipsis,
                });
            }
        }
    }
    placed
}

/// Where `text` may be cut: after each character not followed by a combining mark, a
/// joiner or a variation selector (a letter keeps its strike-through), the whole text last.
fn cut_points(text: &str) -> Vec<usize> {
    let mut ends: Vec<usize> = text
        .char_indices()
        .skip(1)
        .filter(|(_, c)| !is_mark(*c))
        .map(|(index, _)| index)
        .collect();
    ends.push(text.len());
    ends
}

/// A character drawn on the one before it: the combining marks (diacritics, the
/// strike-through U+0336), zero-width joiners and variation selectors.
fn is_mark(c: char) -> bool {
    matches!(c,
        '\u{0300}'..='\u{036F}'
        | '\u{0483}'..='\u{0489}'
        | '\u{0591}'..='\u{05BD}'
        | '\u{0610}'..='\u{061A}'
        | '\u{064B}'..='\u{065F}'
        | '\u{0900}'..='\u{0903}'
        | '\u{093A}'..='\u{094F}'
        | '\u{1AB0}'..='\u{1AFF}'
        | '\u{1DC0}'..='\u{1DFF}'
        | '\u{200C}'..='\u{200D}'
        | '\u{20D0}'..='\u{20FF}'
        | '\u{302A}'..='\u{302F}'
        | '\u{3099}'..='\u{309A}'
        | '\u{FE00}'..='\u{FE0F}'
        | '\u{FE20}'..='\u{FE2F}'
        | '\u{E0100}'..='\u{E01EF}')
}

/// The side of an emoji's box in a name `size` large on `line_height` lines, as
/// [`EmojiText`] draws it.
#[must_use]
pub fn emoji_side(size: f32, line_height: f32) -> f32 {
    (size * EMOJI_EM).min(line_height.max(size))
}

/// A name drawn by [`EmojiText`]: `text` with its emoji images from `images` (`None`: the
/// glyphs), 16 px on a 20 px line in the default font, in the surrounding text colour.
pub fn name<'a>(text: &str, images: Option<&EmojiImages<'_>>) -> EmojiText<'a> {
    EmojiText::new(pieces(text, images))
}

/// A channel's name (a channel, thread, forum post or category) on one line: [`name`] with
/// its custom emoji drawn as their images ([`channel_pieces`]).
#[must_use]
pub fn channel_name<'a>(text: &str, images: Option<&EmojiImages<'_>>) -> EmojiText<'a> {
    EmojiText::new(channel_pieces(text, images))
}

/// [`channel_name`] when `channel` (a guild channel's name), else [`name`]: for a label that
/// is a channel's or a DM's.
#[must_use]
pub fn name_of<'a>(text: &str, images: Option<&EmojiImages<'_>>, channel: bool) -> EmojiText<'a> {
    if channel {
        channel_name(text, images)
    } else {
        name(text, images)
    }
}

/// How far under the baseline the bottom of a wrapped name's emoji sits, in em: about where
/// a colour emoji glyph's bottom is.
const FLOW_BASELINE_SHIFT: f32 = 0.2;

/// A name that wraps (a thread's welcome heading, `overflow-wrap: anywhere`): its text and
/// its emoji images, `size` large on `line_height` lines in `font`, in `color` (`None`: the
/// surrounding colour).
pub fn flow<'a, M: Clone + 'a>(
    text: &str,
    images: Option<&EmojiImages<'_>>,
    font: Font,
    size: f32,
    line_height: f32,
    color: Option<Color>,
) -> InlineFlow<'a, M> {
    flow_pieces(pieces(text, images), font, size, line_height, color)
}

/// [`flow`] of pieces already cut ([`channel_pieces`] for a channel's name).
pub fn flow_pieces<'a, M: Clone + 'a>(
    pieces: Vec<Piece>,
    font: Font,
    size: f32,
    line_height: f32,
    color: Option<Color>,
) -> InlineFlow<'a, M> {
    let side = size * EMOJI_EM;
    let runs = pieces
        .into_iter()
        .map(|piece| match piece {
            Piece::Text(text) => {
                let mut run = Run::text(text, font, size);
                if let Run::Text {
                    color: run_color, ..
                } = &mut run
                {
                    *run_color = color;
                }
                run
            }
            Piece::Emoji { glyph, image } => {
                let content: Element<'a, M, Theme> = match image {
                    Some(handle) => iced::widget::svg(handle)
                        .width(side)
                        .height(side)
                        .content_fit(iced::ContentFit::Contain)
                        .into(),
                    None => iced::widget::container(
                        iced::widget::text(glyph)
                            .size(side * GLYPH_SCALE)
                            .line_height(LineHeight::Absolute(Pixels(side))),
                    )
                    .center_x(side)
                    .center_y(side)
                    .into(),
                };
                Run::boxed(side, side, size * FLOW_BASELINE_SHIFT, content)
            }
            Piece::Custom { image, .. } => {
                let content: Element<'a, M, Theme> = match image {
                    Some(handle) => iced::widget::image(handle)
                        .width(side)
                        .height(side)
                        .content_fit(iced::ContentFit::Contain)
                        .into(),
                    None => iced::widget::Space::new().width(side).height(side).into(),
                };
                Run::boxed(side, side, size * FLOW_BASELINE_SHIFT, content)
            }
        })
        .collect();
    InlineFlow::new(runs).size(size).line_height(line_height)
}

/// The text's style, as `text`'s.
type StyleFn<'a> = Box<dyn Fn(&Theme) -> Style + 'a>;

/// One line of text and emoji images, cut with an ellipsis ([`name`]).
pub struct EmojiText<'a> {
    pieces: Vec<Piece>,
    size: f32,
    line_height: f32,
    /// `None`: the renderer's default font, as `text`'s.
    font: Option<Font>,
    width: Length,
    style: Option<StyleFn<'a>>,
    opacity: f32,
}

impl<'a> EmojiText<'a> {
    #[must_use]
    pub fn new(pieces: Vec<Piece>) -> Self {
        Self {
            pieces,
            size: 16.0,
            line_height: 20.0,
            font: None,
            width: Length::Shrink,
            style: None,
            opacity: 1.0,
        }
    }

    #[must_use]
    pub fn size(mut self, size: f32) -> Self {
        self.size = size;
        self
    }

    #[must_use]
    pub fn line_height(mut self, line_height: f32) -> Self {
        self.line_height = line_height;
        self
    }

    #[must_use]
    pub fn font(mut self, font: Font) -> Self {
        self.font = Some(font);
        self
    }

    /// `Shrink` (the default): as wide as the name, at most the room given.
    #[must_use]
    pub fn width(mut self, width: impl Into<Length>) -> Self {
        self.width = width.into();
        self
    }

    /// The text's colour, as `text`'s style gives it; without one, the surrounding colour.
    #[must_use]
    pub fn style(mut self, style: impl Fn(&Theme) -> Style + 'a) -> Self {
        self.style = Some(Box::new(style));
        self
    }

    /// The emoji images' opacity (a muted channel's row is at half opacity; its text
    /// colour says so for the text).
    #[must_use]
    pub fn opacity(mut self, opacity: f32) -> Self {
        self.opacity = opacity;
        self
    }

    /// The side of an emoji's box.
    fn emoji_size(&self) -> f32 {
        emoji_side(self.size, self.line_height)
    }

    fn key(&self) -> u64 {
        let mut hasher = std::collections::hash_map::DefaultHasher::new();
        self.size.to_bits().hash(&mut hasher);
        self.line_height.to_bits().hash(&mut hasher);
        self.font.hash(&mut hasher);
        for piece in &self.pieces {
            match piece {
                Piece::Text(text) => (0u8, text).hash(&mut hasher),
                Piece::Emoji { glyph, .. } => (1u8, glyph).hash(&mut hasher),
                Piece::Custom { id, .. } => (2u8, id.0).hash(&mut hasher),
            }
        }
        hasher.finish()
    }

    fn paragraph(&self, text: &str, size: f32) -> Paragraph {
        Paragraph::with_text(core_text::Text {
            content: text,
            bounds: Size::INFINITE,
            size: Pixels(size),
            line_height: LineHeight::Absolute(Pixels(self.line_height)),
            font: self.font.unwrap_or_default(),
            align_x: Alignment::Default,
            align_y: alignment::Vertical::Top,
            shaping: Shaping::default(),
            wrapping: Wrapping::None,
        })
    }
}

/// What the widget keeps between layouts: the pieces placed for a key and a room.
#[derive(Default)]
struct State {
    key: u64,
    room: f32,
    placed: Vec<Placed>,
    /// One per placed piece: the text's paragraph, or the emoji's fallback glyph.
    paragraphs: Vec<Paragraph>,
    width: f32,
}

impl<Message> Widget<Message, Theme, Renderer> for EmojiText<'_> {
    fn size(&self) -> Size<Length> {
        Size::new(self.width, Length::Shrink)
    }

    fn tag(&self) -> tree::Tag {
        tree::Tag::of::<State>()
    }

    fn state(&self) -> tree::State {
        tree::State::new(State {
            key: u64::MAX,
            room: f32::NAN,
            ..State::default()
        })
    }

    fn layout(
        &mut self,
        tree: &mut Tree,
        renderer: &Renderer,
        limits: &layout::Limits,
    ) -> layout::Node {
        if self.font.is_none() {
            self.font = Some(renderer.default_font());
        }
        let limits = limits.width(self.width).height(self.line_height);
        let room = limits.max().width;
        let key = self.key();
        let state = tree.state.downcast_mut::<State>();
        if state.key != key || state.room.to_bits() != room.to_bits() {
            let emoji = self.emoji_size();
            let mut measure = |text: &str| self.paragraph(text, self.size).min_bounds().width;
            let placed = fit(&self.pieces, room, emoji, &mut measure);
            state.paragraphs = placed
                .iter()
                .map(|placed| match &placed.kind {
                    PlacedKind::Text(text) => self.paragraph(text, self.size),
                    PlacedKind::Emoji(index) => match &self.pieces[*index] {
                        Piece::Emoji { glyph, .. } => self.paragraph(glyph, emoji * GLYPH_SCALE),
                        Piece::Text(text) => self.paragraph(text, self.size),
                        // No glyph: the box stays empty until the image has loaded.
                        Piece::Custom { .. } => self.paragraph("", self.size),
                    },
                })
                .collect();
            state.width = placed.last().map_or(0.0, |last| last.x + last.width);
            state.placed = placed;
            state.key = key;
            state.room = room;
        }
        let size = limits.resolve(
            self.width,
            Length::Shrink,
            Size::new(state.width, self.line_height),
        );
        layout::Node::new(size)
    }

    /// The whole name, as `text` reports its content (tests and accessibility read it); a
    /// custom emoji is its `:name:`.
    fn operate(
        &mut self,
        _tree: &mut Tree,
        layout: Layout<'_>,
        _renderer: &Renderer,
        operation: &mut dyn iced::advanced::widget::Operation,
    ) {
        let name: String = self.pieces.iter().map(Piece::plain).collect();
        operation.text(None, layout.bounds(), &name);
    }

    fn draw(
        &self,
        tree: &Tree,
        renderer: &mut Renderer,
        theme: &Theme,
        style: &renderer::Style,
        layout: Layout<'_>,
        _cursor: mouse::Cursor,
        viewport: &Rectangle,
    ) {
        let state = tree.state.downcast_ref::<State>();
        let bounds = layout.bounds();
        let Some(clip) = bounds.intersection(viewport) else {
            return;
        };
        let color: Color = self
            .style
            .as_ref()
            .and_then(|style| style(theme).color)
            .unwrap_or(style.text_color);
        let emoji = self.emoji_size();
        for (placed, paragraph) in state.placed.iter().zip(&state.paragraphs) {
            let x = bounds.x + placed.x;
            match &placed.kind {
                PlacedKind::Text(_) => {
                    renderer.fill_paragraph(paragraph, Point::new(x, bounds.y), color, clip);
                }
                PlacedKind::Emoji(index) => {
                    let y = bounds.y + (self.line_height - emoji) / 2.0;
                    let image = match &self.pieces[*index] {
                        Piece::Emoji { image, .. } => image.as_ref(),
                        Piece::Text(_) => None,
                        Piece::Custom { image, .. } => {
                            if let Some(handle) = image {
                                draw_custom(
                                    renderer,
                                    handle,
                                    Rectangle::new(Point::new(x, y), Size::new(emoji, emoji)),
                                    clip,
                                    self.opacity,
                                );
                            }
                            continue;
                        }
                    };
                    match image {
                        Some(handle) => renderer.draw_svg(
                            Svg::new(handle.clone()).opacity(self.opacity),
                            Rectangle::new(Point::new(x, y), Size::new(emoji, emoji)),
                            clip,
                        ),
                        None => {
                            let glyph = paragraph.min_bounds().width;
                            renderer.fill_paragraph(
                                paragraph,
                                Point::new(x + (emoji - glyph) / 2.0, bounds.y),
                                color,
                                clip,
                            );
                        }
                    }
                }
            }
        }
    }
}

/// A custom emoji's image in its box, kept whole (`object-fit: contain`).
fn draw_custom(
    renderer: &mut Renderer,
    handle: &iced::widget::image::Handle,
    target: Rectangle,
    clip: Rectangle,
    opacity: f32,
) {
    let target = match renderer.measure_image(handle) {
        Some(size) if size.width > 0 && size.height > 0 => {
            let (width, height) = (size.width as f32, size.height as f32);
            let scale = (target.width / width).min(target.height / height);
            let fitted = Size::new(width * scale, height * scale);
            Rectangle::new(
                Point::new(
                    target.x + (target.width - fitted.width) / 2.0,
                    target.y + (target.height - fitted.height) / 2.0,
                ),
                fitted,
            )
        }
        _ => target,
    };
    let mut image = advanced_image::Image::new(handle.clone());
    image.opacity = opacity;
    renderer.draw_image(image, target, clip);
}

impl<'a, Message: 'a> From<EmojiText<'a>> for Element<'a, Message, Theme> {
    fn from(text: EmojiText<'a>) -> Self {
        Element::new(text)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Every character 10 px wide, the ellipsis too; marks have no width.
    fn measure(text: &str) -> f32 {
        text.chars().filter(|c| !is_mark(*c)).count() as f32 * 10.0
    }

    fn texts(placed: &[Placed], pieces: &[Piece]) -> Vec<String> {
        placed
            .iter()
            .map(|placed| match &placed.kind {
                PlacedKind::Text(text) => text.clone(),
                PlacedKind::Emoji(index) => match &pieces[*index] {
                    Piece::Emoji { glyph, .. } => format!("[{glyph}]"),
                    Piece::Custom { name, .. } => format!("[:{name}:]"),
                    Piece::Text(text) => text.clone(),
                },
            })
            .collect()
    }

    const DONE: &str = "✅ s̶e̶a̶r̶c̶h̶ ̶b̶o̶x̶";

    #[test]
    fn emoji_and_struck_text_are_split() {
        let pieces = pieces(DONE, None);
        assert_eq!(
            pieces,
            vec![
                Piece::Emoji {
                    glyph: "✅".to_owned(),
                    image: None
                },
                Piece::Text(" s̶e̶a̶r̶c̶h̶ ̶b̶o̶x̶".to_owned()),
            ]
        );
        assert_eq!(
            super::pieces("general", None),
            vec![Piece::Text("general".to_owned())]
        );
        // The plain-text symbols stay text, as in messages.
        assert_eq!(
            super::pieces("Fluxer™", None),
            vec![Piece::Text("Fluxer™".to_owned())]
        );
        assert_eq!(
            super::pieces("🎮 games 👍🏽", None)
                .iter()
                .filter(|piece| matches!(piece, Piece::Emoji { .. }))
                .count(),
            2
        );
    }

    /// #1363: a paragraph break never reaches the text of a name.
    #[test]
    fn paragraph_breaks_become_spaces() {
        for separator in [
            '\n', '\r', '\u{1C}', '\u{1D}', '\u{1E}', '\u{85}', '\u{2029}',
        ] {
            let name = format!("Ada{separator}עדה 🎮{separator}");
            let text: String = pieces(&name, None).iter().map(Piece::plain).collect();
            assert_eq!(text, "Ada עדה 🎮 ", "U+{:04X}", u32::from(separator));
        }
        // U+2028 (line separator) is bidi class WS, not a paragraph break: kept.
        assert_eq!(one_line("a\u{2028}b"), "a\u{2028}b");
        assert!(matches!(one_line("Ada"), std::borrow::Cow::Borrowed("Ada")));
    }

    #[test]
    fn a_name_that_fits_is_whole() {
        let pieces = pieces(DONE, None);
        let placed = fit(&pieces, 200.0, 19.0, &mut measure);
        assert_eq!(texts(&placed, &pieces), vec!["[✅]", " s̶e̶a̶r̶c̶h̶ ̶b̶o̶x̶"]);
        assert_eq!(placed[1].x, 19.0);
    }

    #[test]
    fn a_long_name_ends_with_an_ellipsis_between_marks() {
        let pieces = pieces(DONE, None);
        // 19 for the emoji, then room for " s̶e̶" and the ellipsis.
        let placed = fit(&pieces, 19.0 + 40.0, 19.0, &mut measure);
        assert_eq!(texts(&placed, &pieces), vec!["[✅]", " s̶e̶…"]);
        // The cut keeps each letter's strike-through.
        let PlacedKind::Text(cut) = &placed[1].kind else {
            panic!("text");
        };
        assert!(cut.ends_with("e\u{336}…"));
    }

    #[test]
    fn an_emoji_is_never_cut() {
        let pieces = pieces("abc 🎮🎮", None);
        // "abc " is 40, each emoji 19: the first fits with the ellipsis, the second does not.
        let placed = fit(&pieces, 40.0 + 19.0 + 15.0, 19.0, &mut measure);
        assert_eq!(texts(&placed, &pieces), vec!["abc ", "[🎮]", "…"]);
        // Too narrow for the emoji: the text loses its trailing space for the ellipsis.
        let placed = fit(&pieces, 55.0, 19.0, &mut measure);
        assert_eq!(texts(&placed, &pieces), vec!["abc…"]);
    }

    #[test]
    fn no_room_leaves_the_ellipsis() {
        let pieces = pieces("general", None);
        let placed = fit(&pieces, 5.0, 19.0, &mut measure);
        assert_eq!(texts(&placed, &pieces), vec!["…"]);
    }

    /// A made-up custom emoji id.
    const WAVE: u64 = 1_100_000_000_000_000_001;
    const PARTY: u64 = 1_100_000_000_000_000_002;

    fn custom(id: u64, name: &str, animated: bool) -> Piece {
        Piece::Custom {
            id: Snowflake(id),
            name: name.to_owned(),
            animated,
            image: None,
        }
    }

    #[test]
    fn custom_emoji_tokens_are_pieces() {
        // Static and animated.
        assert_eq!(
            channel_pieces(&format!("<:wave:{WAVE}>hi<a:party:{PARTY}>"), None),
            vec![
                custom(WAVE, "wave", false),
                Piece::Text("hi".to_owned()),
                custom(PARTY, "party", true),
            ]
        );
        // Mixed with Unicode emoji, on either side.
        assert_eq!(
            channel_pieces(&format!("🎮 <a:party:{PARTY}> ✅"), None),
            vec![
                Piece::Emoji {
                    glyph: "🎮".to_owned(),
                    image: None
                },
                Piece::Text(" ".to_owned()),
                custom(PARTY, "party", true),
                Piece::Text(" ".to_owned()),
                Piece::Emoji {
                    glyph: "✅".to_owned(),
                    image: None
                },
            ]
        );
        // Malformed tokens stay text.
        for name in [
            "<:w:12>",
            "<:wave:012>",
            "<a:wave>",
            "<:wave:12",
            "<x:wave:12>",
        ] {
            assert_eq!(
                channel_pieces(name, None),
                vec![Piece::Text(name.to_owned())],
                "{name}"
            );
        }
    }

    /// A name that is not a channel's (a user's, a guild's, a DM's, a role's) shows a token
    /// as text: only channel names may hold custom emoji.
    #[test]
    fn other_names_show_tokens_as_text() {
        let name = format!("<:wave:{WAVE}> Ada");
        assert_eq!(pieces(&name, None), vec![Piece::Text(name.clone())]);
        assert_eq!(
            channel_pieces(&name, None),
            vec![custom(WAVE, "wave", false), Piece::Text(" Ada".to_owned())]
        );
        // Unicode emoji are images in both.
        assert!(matches!(
            pieces(&format!("🎮 <:wave:{WAVE}>"), None)[0],
            Piece::Emoji { .. }
        ));
    }

    #[test]
    fn joined_names_share_their_seam() {
        assert_eq!(
            joined(channel_pieces("Hangout", None), pieces(" / Forked", None)),
            pieces("Hangout / Forked", None)
        );
        assert_eq!(
            joined(
                channel_pieces(&format!("<:wave:{WAVE}>"), None),
                pieces(" / Forked", None)
            ),
            vec![
                custom(WAVE, "wave", false),
                Piece::Text(" / Forked".to_owned())
            ]
        );
    }

    #[test]
    fn an_ellipsis_never_cuts_a_custom_emoji() {
        let pieces = channel_pieces(&format!("abc <:wave:{WAVE}><a:party:{PARTY}>"), None);
        // "abc " is 40, each emoji 19: the first fits with the ellipsis, the second does not.
        let placed = fit(&pieces, 40.0 + 19.0 + 15.0, 19.0, &mut measure);
        assert_eq!(texts(&placed, &pieces), vec!["abc ", "[:wave:]", "…"]);
        // Too narrow for the first: the text keeps the ellipsis, no half emoji.
        let placed = fit(&pieces, 55.0, 19.0, &mut measure);
        assert_eq!(texts(&placed, &pieces), vec!["abc…"]);
        // Room for all: whole.
        let placed = fit(&pieces, 200.0, 19.0, &mut measure);
        assert_eq!(
            texts(&placed, &pieces),
            vec!["abc ", "[:wave:]", "[:party:]"]
        );
    }

    #[test]
    fn a_custom_emoji_reads_as_its_name() {
        let name: String = channel_pieces(&format!("<a:party:{PARTY}>-room"), None)
            .iter()
            .map(Piece::plain)
            .collect();
        assert_eq!(name, ":party:-room");
    }

    #[test]
    fn wanted_lists_the_twemoji() {
        let endpoints = Endpoints {
            api: String::new(),
            api_client: String::new(),
            api_public: String::new(),
            gateway: String::new(),
            media: String::new(),
            static_cdn: "https://static.example".to_owned(),
            webapp: String::new(),
            upload_relay: None,
            invite: None,
            marketing: None,
            gift: None,
        };
        let urls = wanted(DONE, &endpoints);
        assert_eq!(urls.len(), 1);
        assert!(urls[0].path().contains("2705"), "{}", urls[0]);
        assert!(wanted("general", &endpoints).is_empty());
    }

    #[test]
    fn wanted_lists_custom_emoji_stills_and_animations() {
        let endpoints = Endpoints {
            api: String::new(),
            api_client: String::new(),
            api_public: String::new(),
            gateway: String::new(),
            media: "https://media.example".to_owned(),
            static_cdn: "https://static.example".to_owned(),
            webapp: String::new(),
            upload_relay: None,
            invite: None,
            marketing: None,
            gift: None,
        };
        let name = format!("✅ <:wave:{WAVE}> <a:party:{PARTY}>");
        // A name that is not a channel's asks for the Twemoji only.
        assert_eq!(wanted(&name, &endpoints).len(), 1);
        let still = channel_wanted(&name, &endpoints);
        assert_eq!(still.len(), 3, "{still:?}");
        assert!(
            still[0].path().ends_with(&format!("/emojis/{WAVE}.webp")),
            "{}",
            still[0]
        );
        assert!(
            still[1].path().ends_with(&format!("/emojis/{PARTY}.webp")),
            "{}",
            still[1]
        );
        // The still is what messages ask for (not animated).
        assert!(
            !still[1]
                .query()
                .unwrap_or_default()
                .contains("animated=true")
        );
        let animated = channel_wanted_animated(&name, &endpoints);
        assert_eq!(animated.len(), 1, "{animated:?}");
        assert!(animated[0].path().contains(&PARTY.to_string()));
        assert!(
            animated[0]
                .query()
                .unwrap_or_default()
                .contains("animated=true")
        );
        assert!(channel_wanted_animated("general", &endpoints).is_empty());
    }
}
