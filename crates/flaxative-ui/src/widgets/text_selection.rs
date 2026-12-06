//! Selecting and copying message text with the mouse, within one message (#946; the spec
//! is `docs/superpowers/specs/2026-11-19-fluxer-native-text-selection-design.md`).
//!
//! The selection is view state of the message list it was made in ([`TextSelection`]): which
//! list, which message, and two positions in its text, `anchor` (where the drag started) and
//! `focus` (where the pointer is). A position ([`TextPos`]) is a block of the message (a
//! paragraph or a code block, in document order, as
//! [`rich_text::selectable_blocks`](crate::widgets::rich_text::selectable_blocks) lists them)
//! and a character offset in that block's displayed text ([`BlockText`]). A selection across
//! messages would give `anchor` and `focus` a message each; nothing here assumes they share
//! one beyond [`TextSelection::message`].
//!
//! The pieces:
//!
//! - The model: [`word_at`] and [`block_at`] (double and triple click), [`press`],
//!   [`copied_text`] (what Ctrl+C and the menu's "Copy" put on the clipboard). Pure.
//! - [`Leaf`]: what a widget that draws one block knows of the selection (its block, whether
//!   it is the message's first or last, the marks), and [`Gesture`], the press, drag and
//!   click counting every such widget shares. The [`InlineFlow`](super::inline_flow) widget
//!   is one; [`selectable`] wraps iced's `rich_text` and `text` (right-to-left paragraphs,
//!   paragraphs without emoji, code blocks) into another.
//! - [`root`]: wraps the window's content. With a selection, a left press anywhere clears it
//!   before the widgets see the press (a press on text then starts a new one), a release
//!   ends the drag, and Ctrl+C copies it unless a text input with a selection of its own
//!   copied first.
//!
//! The selected text is user content: [`SelectedText`] and [`BlockText`] keep it out of
//! their `Debug` output, and nothing here logs it.

use std::fmt;
use std::hash::{Hash, Hasher};
use std::ops::Range;

use fluxer_proto::Snowflake;
use iced::advanced::graphics::text::cosmic_text;
use iced::advanced::layout::{self, Layout};
use iced::advanced::renderer::{self, Quad};
use iced::advanced::text::{self as core_text, Paragraph as _};
use iced::advanced::widget::{Operation, Tree, tree};
use iced::advanced::{Clipboard, Renderer as _, Shell, Widget, clipboard, overlay};
use iced::alignment;
use iced::keyboard;
use iced::widget::text::{Alignment, LineHeight, Shaping, Span, Wrapping};
use iced::{Element, Event as IcedEvent, Font, Length, Pixels, Point, Rectangle, Size, Vector};
use iced::{mouse, touch};

use crate::theme::Theme;

type Renderer = iced::Renderer;
type Paragraph = <Renderer as core_text::Renderer>::Paragraph;

/// A press that moves further than this (in logical pixels) is a drag: on a link, it selects
/// instead of opening the link.
pub const DRAG_THRESHOLD: f32 = 4.0;

/// The message list a selection was made in.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash)]
pub enum List {
    /// The selected channel's list.
    #[default]
    Channel,
    /// The thread side panel's.
    ThreadPanel,
}

/// A place in a message's text: a block (in document order) and a character offset in its
/// displayed text (`0..=len`).
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub struct TextPos {
    pub block: usize,
    pub offset: usize,
}

impl TextPos {
    #[must_use]
    pub const fn new(block: usize, offset: usize) -> Self {
        Self { block, offset }
    }
}

/// How many presses in a row a press is.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Clicks {
    Single,
    /// Selects the word.
    Double,
    /// Selects the block (the line of a paragraph, or the whole code block).
    Triple,
}

/// What a block's widget reports.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Event {
    /// The left button went down at `pos` (or a press on a link turned into a drag: `pos`
    /// is where it went down).
    Press { pos: TextPos, clicks: Clicks },
    /// The pointer moved to `pos` while the button is held.
    Drag(TextPos),
}

/// The ends of a message's selection, as its widgets draw it.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Marks {
    pub anchor: TextPos,
    pub focus: TextPos,
    /// The button is still held: moves extend the selection.
    pub dragging: bool,
}

impl Marks {
    /// The ends in document order.
    #[must_use]
    pub fn range(&self) -> (TextPos, TextPos) {
        if self.anchor <= self.focus {
            (self.anchor, self.focus)
        } else {
            (self.focus, self.anchor)
        }
    }

    /// Nothing is selected (a caret).
    #[must_use]
    pub fn is_empty(&self) -> bool {
        self.anchor == self.focus
    }

    /// The characters of `block` (which has `len`) that are selected, when any are.
    #[must_use]
    pub fn in_block(&self, block: usize, len: usize) -> Option<Range<usize>> {
        let (start, end) = self.range();
        if self.is_empty() || block < start.block || block > end.block {
            return None;
        }
        let from = if block == start.block {
            start.offset.min(len)
        } else {
            0
        };
        let to = if block == end.block {
            end.offset.min(len)
        } else {
            len
        };
        (from < to).then_some(from..to)
    }
}

/// The one selection of the window: in which list, in which message, and its ends.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct TextSelection {
    pub list: List,
    pub message: Snowflake,
    pub anchor: TextPos,
    pub focus: TextPos,
    /// The button is still held.
    pub dragging: bool,
    /// A hash of the message's content when the selection was made: an edit clears it.
    pub content: u64,
}

impl TextSelection {
    #[must_use]
    pub fn marks(&self) -> Marks {
        Marks {
            anchor: self.anchor,
            focus: self.focus,
            dragging: self.dragging,
        }
    }

    /// Something is selected, not just a caret.
    #[must_use]
    pub fn is_selected(&self) -> bool {
        self.anchor != self.focus
    }
}

/// A hash of a message's content, for [`TextSelection::content`].
#[must_use]
pub fn content_hash(content: &str) -> u64 {
    let mut hasher = std::collections::hash_map::DefaultHasher::new();
    content.hash(&mut hasher);
    hasher.finish()
}

/// What a block is, for [`block_at`].
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum BlockKind {
    /// A paragraph (or a quote's): a triple click selects one of its lines.
    Text,
    /// A code block: a triple click selects all of it.
    Code,
}

/// A block's displayed text, as positions count it: what is drawn, emoji as their text
/// (the Unicode emoji, `:name:` of a custom one), mentions as shown.
#[derive(Clone, PartialEq, Eq)]
pub struct BlockText {
    pub text: String,
    pub kind: BlockKind,
    /// Characters drawn but never copied: the text of spoilers that are not revealed.
    pub hidden: Vec<Range<usize>>,
}

impl BlockText {
    /// Its length in characters.
    #[must_use]
    pub fn len(&self) -> usize {
        self.text.chars().count()
    }

    #[must_use]
    pub fn is_empty(&self) -> bool {
        self.text.is_empty()
    }
}

impl fmt::Debug for BlockText {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("BlockText")
            .field("kind", &self.kind)
            .field("chars", &self.len())
            .finish_non_exhaustive()
    }
}

/// Text copied out of a message. Its `Debug` says how long it is, never what it says.
#[derive(Clone, PartialEq, Eq)]
pub struct SelectedText(String);

impl SelectedText {
    #[must_use]
    pub fn new(text: String) -> Self {
        Self(text)
    }

    #[must_use]
    pub fn as_str(&self) -> &str {
        &self.0
    }

    #[must_use]
    pub fn into_string(self) -> String {
        self.0
    }
}

impl fmt::Debug for SelectedText {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "SelectedText({} chars)", self.0.chars().count())
    }
}

/// What a character is, for word boundaries.
#[derive(Clone, Copy, PartialEq, Eq)]
enum CharClass {
    Word,
    Space,
    /// Punctuation, symbols, emoji, a line break: a word of its own.
    Other,
}

fn class(c: char) -> CharClass {
    if c.is_alphanumeric() || c == '_' {
        CharClass::Word
    } else if c.is_whitespace() && c != '\n' {
        CharClass::Space
    } else {
        CharClass::Other
    }
}

/// The word of `text` at character `offset` (a double click): a run of letters, digits and
/// `_`, a run of spaces, or one other character. At the end of the text, the last word.
#[must_use]
pub fn word_at(text: &str, offset: usize) -> Range<usize> {
    let chars: Vec<char> = text.chars().collect();
    if chars.is_empty() {
        return 0..0;
    }
    let at = offset.min(chars.len() - 1);
    let kind = class(chars[at]);
    if kind == CharClass::Other {
        return at..at + 1;
    }
    let mut start = at;
    while start > 0 && class(chars[start - 1]) == kind {
        start -= 1;
    }
    let mut end = at + 1;
    while end < chars.len() && class(chars[end]) == kind {
        end += 1;
    }
    start..end
}

/// The block at character `offset` of `block` (a triple click): the line of a paragraph
/// (between line breaks: a paragraph line or a quote line), or all of a code block.
#[must_use]
pub fn block_at(block: &BlockText, offset: usize) -> Range<usize> {
    let chars: Vec<char> = block.text.chars().collect();
    if block.kind == BlockKind::Code {
        return 0..chars.len();
    }
    let at = offset.min(chars.len());
    let start = chars[..at]
        .iter()
        .rposition(|c| *c == '\n')
        .map_or(0, |index| index + 1);
    let end = chars[at..]
        .iter()
        .position(|c| *c == '\n')
        .map_or(chars.len(), |index| at + index);
    start..end
}

/// `pos` inside the message's blocks.
#[must_use]
pub fn clamp(blocks: &[BlockText], pos: TextPos) -> TextPos {
    let Some(last) = blocks.len().checked_sub(1) else {
        return TextPos::default();
    };
    let block = pos.block.min(last);
    TextPos::new(block, pos.offset.min(blocks[block].len()))
}

/// The `(anchor, focus)` a press makes: a caret, the word, or the block.
#[must_use]
pub fn press(blocks: &[BlockText], pos: TextPos, clicks: Clicks) -> (TextPos, TextPos) {
    let pos = clamp(blocks, pos);
    let Some(block) = blocks.get(pos.block) else {
        return (pos, pos);
    };
    let range = match clicks {
        Clicks::Single => return (pos, pos),
        Clicks::Double => word_at(&block.text, pos.offset),
        Clicks::Triple => block_at(block, pos.offset),
    };
    (
        TextPos::new(pos.block, range.start),
        TextPos::new(pos.block, range.end),
    )
}

/// The plain text of the selection between `marks` (rule 6 of the spec): what is displayed,
/// one newline between blocks, code exactly as written; text under a spoiler that is not
/// revealed is left out. `None` when nothing is selected.
#[must_use]
pub fn copied_text(blocks: &[BlockText], marks: &Marks) -> Option<SelectedText> {
    if marks.is_empty() || blocks.is_empty() {
        return None;
    }
    let (start, end) = marks.range();
    let (start, end) = (clamp(blocks, start), clamp(blocks, end));
    let mut out = String::new();
    for (index, block) in blocks
        .iter()
        .enumerate()
        .take(end.block + 1)
        .skip(start.block)
    {
        if index > start.block {
            out.push('\n');
        }
        let from = if index == start.block {
            start.offset
        } else {
            0
        };
        let to = if index == end.block {
            end.offset
        } else {
            block.len()
        };
        for (offset, c) in block.text.chars().enumerate() {
            if offset >= from
                && offset < to
                && !block.hidden.iter().any(|range| range.contains(&offset))
            {
                out.push(c);
            }
        }
    }
    (!out.is_empty()).then_some(SelectedText(out))
}

/// The byte index of character `offset` of `text` (its length past the end).
#[must_use]
pub fn byte_of(text: &str, offset: usize) -> usize {
    text.char_indices()
        .nth(offset)
        .map_or(text.len(), |(index, _)| index)
}

/// The number of characters before byte `index` of `text`.
#[must_use]
pub fn chars_before(text: &str, index: usize) -> usize {
    let index = index.min(text.len());
    text.char_indices()
        .take_while(|(at, _)| *at < index)
        .count()
}

/// Whether a message row's text can be selected, and the row's selection.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum RowSelection {
    /// Not selectable (a preview, a search result, a pinned message).
    #[default]
    Off,
    /// Selectable; the marks when the selection is in this message.
    On(Option<Marks>),
}

/// A widget's block in its message's selection.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Leaf {
    /// Its index among the message's blocks.
    pub block: usize,
    /// It is the message's first block: a drag above it selects to the message's start.
    pub first: bool,
    /// It is the last: a drag below it selects to the message's end.
    pub last: bool,
    /// The message's selection, when it has one.
    pub marks: Option<Marks>,
}

impl Leaf {
    /// The selected characters of this block (which has `len`).
    #[must_use]
    pub fn selected(&self, len: usize) -> Option<Range<usize>> {
        self.marks?.in_block(self.block, len)
    }

    fn dragging(&self) -> bool {
        self.marks.is_some_and(|marks| marks.dragging)
    }
}

/// What a block's widget does with the release of the button ([`Gesture::release`]).
#[derive(Clone, Copy, Debug, PartialEq)]
pub(crate) enum Release {
    /// Nothing special.
    Plain,
    /// A press on a link did not move: the link opens now, as a click on `at` (where the
    /// press was).
    Click(Point),
    /// A press on a link became a drag: the link does not open.
    Swallow,
}

/// The press, drag and click counting of a block's widget, kept in its tree state.
#[derive(Debug, Default)]
pub(crate) struct Gesture {
    last_click: Option<iced::advanced::mouse::Click>,
    /// A press on a link that has not moved yet: where, and its position in the text.
    pending: Option<(Point, TextPos)>,
    /// A press on a link turned into a drag.
    from_link: bool,
    /// The last position reported by a drag, so that a move inside one character says
    /// nothing.
    last_drag: Option<TextPos>,
}

impl Gesture {
    /// A left press at `at` (layout coordinates), over `pos`; `on_link` when it is on a link
    /// (or a mention, a spoiler): that waits for the release, or for a drag, however many
    /// presses in a row it is (a click on a link acts each time, as in a browser).
    pub(crate) fn press(&mut self, at: Point, pos: TextPos, on_link: bool) -> Option<Event> {
        let click = iced::advanced::mouse::Click::new(at, mouse::Button::Left, self.last_click);
        self.last_click = Some(click);
        self.last_drag = None;
        self.from_link = false;
        let clicks = match click.kind() {
            iced::advanced::mouse::click::Kind::Single => Clicks::Single,
            iced::advanced::mouse::click::Kind::Double => Clicks::Double,
            iced::advanced::mouse::click::Kind::Triple => Clicks::Triple,
        };
        if on_link {
            self.pending = Some((at, pos));
            return None;
        }
        self.pending = None;
        Some(Event::Press { pos, clicks })
    }

    /// The pointer moved to `at` (layout coordinates; `None` when it is unknown). `bounds`
    /// are the widget's, `len` its block's length and `hit` the character offset of a point
    /// inside `bounds`.
    pub(crate) fn moved(
        &mut self,
        leaf: &Leaf,
        at: Option<Point>,
        bounds: Rectangle,
        len: usize,
        hit: &dyn Fn(Point) -> usize,
    ) -> Vec<Event> {
        let Some(at) = at else {
            return Vec::new();
        };
        if let Some((from, pos)) = self.pending {
            if from.distance(at) <= DRAG_THRESHOLD {
                return Vec::new();
            }
            self.pending = None;
            self.from_link = true;
            let to = TextPos::new(leaf.block, hit(inside(bounds, at)));
            self.last_drag = Some(to);
            return vec![
                Event::Press {
                    pos,
                    clicks: Clicks::Single,
                },
                Event::Drag(to),
            ];
        }
        if !leaf.dragging() {
            return Vec::new();
        }
        let to = if at.y < bounds.y {
            leaf.first.then(|| TextPos::new(leaf.block, 0))
        } else if at.y >= bounds.y + bounds.height {
            leaf.last.then(|| TextPos::new(leaf.block, len))
        } else {
            Some(TextPos::new(leaf.block, hit(inside(bounds, at))))
        };
        match to {
            Some(to) if self.last_drag != Some(to) => {
                self.last_drag = Some(to);
                vec![Event::Drag(to)]
            }
            _ => Vec::new(),
        }
    }

    /// The left button went up.
    pub(crate) fn release(&mut self) -> Release {
        self.last_drag = None;
        if let Some((at, _)) = self.pending.take() {
            return Release::Click(at);
        }
        if std::mem::take(&mut self.from_link) {
            return Release::Swallow;
        }
        Release::Plain
    }
}

/// `at` moved inside `bounds`.
fn inside(bounds: Rectangle, at: Point) -> Point {
    Point::new(
        at.x.clamp(bounds.x, bounds.x + bounds.width),
        at.y.clamp(bounds.y, (bounds.y + bounds.height - 0.5).max(bounds.y)),
    )
}

/// The selection colour (`--text-selection`, `::selection` of `.markup` and `.message`).
pub(crate) fn highlight(renderer: &mut Renderer, theme: &Theme, bounds: Rectangle) {
    if bounds.width <= 0.0 || bounds.height <= 0.0 {
        return;
    }
    renderer.fill_quad(
        Quad {
            bounds,
            ..Quad::default()
        },
        theme.colors().text_selection,
    );
}

/// One run of what a [`selectable`] text draws: its text, font and size, which is all its
/// layout depends on.
#[derive(Clone, Debug, PartialEq)]
pub struct Run {
    pub text: String,
    pub font: Option<Font>,
    pub size: Option<f32>,
}

/// How a [`selectable`] text lays out, as the iced widget it wraps does.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Metrics {
    pub font: Font,
    pub size: f32,
    pub line_height: f32,
    pub wrapping: Wrapping,
    /// `rich_text` shapes with `Advanced`; `text` with iced's default.
    pub shaping: Shaping,
}

/// `content` (iced's `rich_text` or `text`, drawing `runs` with `metrics`) as one block of a
/// message's selection: a press on its text starts a selection, a drag extends it, the
/// selected part is drawn in the selection colour behind the glyphs. A press on one of its
/// links waits: it opens the link when released without moving, and selects when it drags.
///
/// To hit-test and highlight, the wrapper lays `runs` out as `content` does; it does so
/// only when the block is pressed or has a selection, once per width.
pub fn selectable<'a, Message: 'a>(
    content: Element<'a, Message, Theme>,
    runs: Vec<Run>,
    metrics: Metrics,
    leaf: Leaf,
    on_select: impl Fn(Event) -> Message + 'a,
) -> Element<'a, Message, Theme> {
    Element::new(Selectable {
        content,
        text: runs.iter().map(|run| run.text.as_str()).collect(),
        runs,
        metrics,
        leaf,
        on_select: Box::new(on_select),
    })
}

struct Selectable<'a, Message> {
    content: Element<'a, Message, Theme>,
    runs: Vec<Run>,
    text: String,
    metrics: Metrics,
    leaf: Leaf,
    on_select: Box<dyn Fn(Event) -> Message + 'a>,
}

#[derive(Default)]
struct SelectableState {
    /// What the shadow was laid out from ([`Selectable::key`]).
    key: u64,
    /// The width the text wraps at, from the last layout.
    bounds: Size,
    /// The text laid out as `content` lays it out, at `bounds`.
    shadow: Option<(Size, Paragraph)>,
    gesture: Gesture,
}

impl<Message> Selectable<'_, Message> {
    fn key(&self) -> u64 {
        let mut hasher = std::collections::hash_map::DefaultHasher::new();
        for run in &self.runs {
            run.text.hash(&mut hasher);
            run.font.hash(&mut hasher);
            run.size.map(f32::to_bits).hash(&mut hasher);
        }
        self.metrics.font.hash(&mut hasher);
        self.metrics.size.to_bits().hash(&mut hasher);
        self.metrics.line_height.to_bits().hash(&mut hasher);
        hasher.finish()
    }

    fn len(&self) -> usize {
        self.text.chars().count()
    }

    /// The selected characters; nothing is counted for a block of a message without a
    /// selection.
    fn selected(&self) -> Option<Range<usize>> {
        self.leaf.marks?;
        self.leaf.selected(self.len())
    }

    /// The laid out text, built when missing or laid out at another width.
    fn ensure_shadow(&self, state: &mut SelectableState) {
        if state
            .shadow
            .as_ref()
            .is_some_and(|(bounds, _)| *bounds == state.bounds)
        {
            return;
        }
        state.key = self.key();
        let spans: Vec<Span<'_, (), Font>> = self
            .runs
            .iter()
            .map(|run| {
                let mut span = Span::new(run.text.as_str());
                span.font = run.font;
                span.size = run.size.map(Pixels);
                span
            })
            .collect();
        let paragraph = Paragraph::with_spans::<()>(core_text::Text {
            content: &spans,
            bounds: state.bounds,
            size: Pixels(self.metrics.size),
            line_height: LineHeight::Absolute(Pixels(self.metrics.line_height)),
            font: self.metrics.font,
            align_x: Alignment::Default,
            align_y: alignment::Vertical::Top,
            shaping: self.metrics.shaping,
            wrapping: self.metrics.wrapping,
        });
        state.shadow = Some((state.bounds, paragraph));
    }

    /// The character offset of `local` (relative to the text's top left).
    fn hit(&self, paragraph: &Paragraph, local: Point) -> usize {
        let buffer = paragraph.buffer();
        let Some(cursor) = buffer.hit(local.x.max(0.0), local.y.max(0.0)) else {
            return if local.y <= 0.0 { 0 } else { self.len() };
        };
        let start = line_starts(buffer)
            .get(cursor.line)
            .copied()
            .unwrap_or(self.text.len());
        chars_before(&self.text, start + cursor.index)
    }

    fn highlights(&self, paragraph: &Paragraph, range: Range<usize>) -> Vec<Rectangle> {
        let buffer = paragraph.buffer();
        let starts = line_starts(buffer);
        let (from, to) = (
            byte_of(&self.text, range.start),
            byte_of(&self.text, range.end),
        );
        let cursor = |byte: usize, affinity| {
            let line = starts
                .iter()
                .rposition(|start| *start <= byte)
                .unwrap_or_default();
            cosmic_text::Cursor::new_with_affinity(line, byte - starts[line], affinity)
        };
        let (start, end) = (
            cursor(from, cosmic_text::Affinity::Before),
            cursor(to, cosmic_text::Affinity::After),
        );
        buffer
            .layout_runs()
            .filter(|run| run.line_i >= start.line && run.line_i <= end.line)
            .filter_map(|run| {
                let from = if run.line_i == start.line {
                    start
                } else {
                    cosmic_text::Cursor::new_with_affinity(
                        run.line_i,
                        0,
                        cosmic_text::Affinity::Before,
                    )
                };
                let to = if run.line_i == end.line {
                    end
                } else {
                    cosmic_text::Cursor::new_with_affinity(
                        run.line_i,
                        run.text.len(),
                        cosmic_text::Affinity::After,
                    )
                };
                let (x, width) = run.highlight(from, to)?;
                Some(Rectangle::new(
                    Point::new(x, run.line_top),
                    Size::new(width, run.line_height),
                ))
            })
            .collect()
    }
}

/// Where each line of `buffer` starts in its text, in bytes.
fn line_starts(buffer: &cosmic_text::Buffer) -> Vec<usize> {
    let mut starts = Vec::with_capacity(buffer.lines.len());
    let mut at = 0;
    for line in &buffer.lines {
        starts.push(at);
        at += line.text().len() + line.ending().as_str().len();
    }
    starts
}

impl<Message> Widget<Message, Theme, Renderer> for Selectable<'_, Message> {
    fn tag(&self) -> tree::Tag {
        tree::Tag::of::<SelectableState>()
    }

    fn state(&self) -> tree::State {
        tree::State::new(SelectableState::default())
    }

    fn children(&self) -> Vec<Tree> {
        vec![Tree::new(&self.content)]
    }

    fn diff(&self, tree: &mut Tree) {
        tree.diff_children(std::slice::from_ref(&self.content));
        // Only a block that was pressed or selected has a shadow to keep in step.
        let state = tree.state.downcast_mut::<SelectableState>();
        if state.shadow.is_some() && state.key != self.key() {
            state.shadow = None;
        }
    }

    fn size(&self) -> Size<Length> {
        self.content.as_widget().size()
    }

    fn layout(
        &mut self,
        tree: &mut Tree,
        renderer: &Renderer,
        limits: &layout::Limits,
    ) -> layout::Node {
        let node = self
            .content
            .as_widget_mut()
            .layout(&mut tree.children[0], renderer, limits);
        let size = self.content.as_widget().size();
        let state = tree.state.downcast_mut::<SelectableState>();
        state.bounds = limits.width(size.width).height(size.height).max();
        if self.selected().is_some() {
            self.ensure_shadow(state);
        }
        node
    }

    fn operate(
        &mut self,
        tree: &mut Tree,
        layout: Layout<'_>,
        renderer: &Renderer,
        operation: &mut dyn Operation,
    ) {
        self.content
            .as_widget_mut()
            .operate(&mut tree.children[0], layout, renderer, operation);
    }

    fn update(
        &mut self,
        tree: &mut Tree,
        event: &IcedEvent,
        layout: Layout<'_>,
        cursor: mouse::Cursor,
        renderer: &Renderer,
        clipboard: &mut dyn Clipboard,
        shell: &mut Shell<'_, Message>,
        viewport: &Rectangle,
    ) {
        let bounds = layout.bounds();
        match event {
            IcedEvent::Mouse(mouse::Event::ButtonPressed(mouse::Button::Left))
            | IcedEvent::Touch(touch::Event::FingerPressed { .. }) => {
                let captured = shell.is_event_captured();
                self.content.as_widget_mut().update(
                    &mut tree.children[0],
                    event,
                    layout,
                    cursor,
                    renderer,
                    clipboard,
                    shell,
                    viewport,
                );
                if captured || matches!(event, IcedEvent::Touch(_)) {
                    return;
                }
                let Some(at) = cursor.position_over(bounds) else {
                    return;
                };
                // The wrapped widget takes a press on one of its links.
                let on_link = shell.is_event_captured();
                let state = tree.state.downcast_mut::<SelectableState>();
                self.ensure_shadow(state);
                let offset = state.shadow.as_ref().map_or(0, |(_, paragraph)| {
                    self.hit(paragraph, Point::new(at.x - bounds.x, at.y - bounds.y))
                });
                if let Some(event) =
                    state
                        .gesture
                        .press(at, TextPos::new(self.leaf.block, offset), on_link)
                {
                    shell.publish((self.on_select)(event));
                }
            }
            IcedEvent::Mouse(mouse::Event::CursorMoved { .. }) => {
                self.content.as_widget_mut().update(
                    &mut tree.children[0],
                    event,
                    layout,
                    cursor,
                    renderer,
                    clipboard,
                    shell,
                    viewport,
                );
                let state = tree.state.downcast_mut::<SelectableState>();
                if !self.leaf.dragging() && state.gesture.pending.is_none() {
                    return;
                }
                self.ensure_shadow(state);
                let Some((_, paragraph)) = state.shadow.as_ref() else {
                    return;
                };
                let hit =
                    |at: Point| self.hit(paragraph, Point::new(at.x - bounds.x, at.y - bounds.y));
                let events = state.gesture.moved(
                    &self.leaf,
                    cursor.land().position(),
                    bounds,
                    self.len(),
                    &hit,
                );
                for event in events {
                    shell.publish((self.on_select)(event));
                }
            }
            IcedEvent::Mouse(mouse::Event::ButtonReleased(mouse::Button::Left)) => {
                let release = tree
                    .state
                    .downcast_mut::<SelectableState>()
                    .gesture
                    .release();
                // A drag that started on a link: the link must not open.
                let cursor = if release == Release::Swallow {
                    mouse::Cursor::Unavailable
                } else {
                    cursor
                };
                self.content.as_widget_mut().update(
                    &mut tree.children[0],
                    event,
                    layout,
                    cursor,
                    renderer,
                    clipboard,
                    shell,
                    viewport,
                );
            }
            _ => self.content.as_widget_mut().update(
                &mut tree.children[0],
                event,
                layout,
                cursor,
                renderer,
                clipboard,
                shell,
                viewport,
            ),
        }
    }

    fn mouse_interaction(
        &self,
        tree: &Tree,
        layout: Layout<'_>,
        cursor: mouse::Cursor,
        viewport: &Rectangle,
        renderer: &Renderer,
    ) -> mouse::Interaction {
        let inner = self.content.as_widget().mouse_interaction(
            &tree.children[0],
            layout,
            cursor,
            viewport,
            renderer,
        );
        if inner == mouse::Interaction::None && cursor.is_over(layout.bounds()) {
            mouse::Interaction::Text
        } else {
            inner
        }
    }

    fn draw(
        &self,
        tree: &Tree,
        renderer: &mut Renderer,
        theme: &Theme,
        style: &renderer::Style,
        layout: Layout<'_>,
        cursor: mouse::Cursor,
        viewport: &Rectangle,
    ) {
        self.content.as_widget().draw(
            &tree.children[0],
            renderer,
            theme,
            style,
            layout,
            cursor,
            viewport,
        );
        let Some(range) = self.selected() else {
            return;
        };
        let state = tree.state.downcast_ref::<SelectableState>();
        let Some((_, paragraph)) = state.shadow.as_ref() else {
            return;
        };
        let origin = layout.bounds().position();
        for bounds in self.highlights(paragraph, range) {
            highlight(renderer, theme, bounds + Vector::new(origin.x, origin.y));
        }
    }

    fn overlay<'b>(
        &'b mut self,
        tree: &'b mut Tree,
        layout: Layout<'b>,
        renderer: &Renderer,
        viewport: &Rectangle,
        translation: Vector,
    ) -> Option<overlay::Element<'b, Message, Theme, Renderer>> {
        self.content.as_widget_mut().overlay(
            &mut tree.children[0],
            layout,
            renderer,
            viewport,
            translation,
        )
    }
}

/// What [`root`] reports.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Root {
    /// The left button went down somewhere: the selection goes (a press on text starts a new
    /// one right after).
    Pressed,
    /// The left button went up: the drag ends.
    Released,
    /// Ctrl+C, and no text input copied a selection of its own.
    Copy,
}

/// `content` (the window's) with the window-wide part of text selection: while `active` (a
/// selection exists), a left press reports [`Root::Pressed`] before `content` sees it, a
/// release [`Root::Released`] after, and Ctrl+C [`Root::Copy`] unless something in
/// `content` wrote to the clipboard on it. Inactive, it only passes events on (it is always
/// there, so that the widget tree keeps its shape and its state when a selection starts).
pub fn root<'a, Message: 'a>(
    content: Element<'a, Message, Theme>,
    active: bool,
    on: impl Fn(Root) -> Message + 'a,
) -> Element<'a, Message, Theme> {
    Element::new(RootWidget {
        content,
        active,
        on: Box::new(on),
    })
}

struct RootWidget<'a, Message> {
    content: Element<'a, Message, Theme>,
    active: bool,
    on: Box<dyn Fn(Root) -> Message + 'a>,
}

/// A clipboard that notes whether it was written to.
struct Noting<'c> {
    inner: &'c mut dyn Clipboard,
    wrote: bool,
}

impl Clipboard for Noting<'_> {
    fn read(&self, kind: clipboard::Kind) -> Option<String> {
        self.inner.read(kind)
    }

    fn write(&mut self, kind: clipboard::Kind, contents: String) {
        self.wrote = true;
        self.inner.write(kind, contents);
    }
}

/// Whether `event` is Ctrl+C (Cmd+C on macOS).
fn is_copy(event: &IcedEvent) -> bool {
    matches!(
        event,
        IcedEvent::Keyboard(keyboard::Event::KeyPressed {
            key,
            physical_key,
            modifiers,
            ..
        }) if modifiers.command()
            && !modifiers.shift()
            && !modifiers.alt()
            && key.to_latin(*physical_key) == Some('c')
    )
}

impl<Message> Widget<Message, Theme, Renderer> for RootWidget<'_, Message> {
    fn children(&self) -> Vec<Tree> {
        vec![Tree::new(&self.content)]
    }

    fn diff(&self, tree: &mut Tree) {
        tree.diff_children(std::slice::from_ref(&self.content));
    }

    fn size(&self) -> Size<Length> {
        self.content.as_widget().size()
    }

    fn layout(
        &mut self,
        tree: &mut Tree,
        renderer: &Renderer,
        limits: &layout::Limits,
    ) -> layout::Node {
        self.content
            .as_widget_mut()
            .layout(&mut tree.children[0], renderer, limits)
    }

    fn operate(
        &mut self,
        tree: &mut Tree,
        layout: Layout<'_>,
        renderer: &Renderer,
        operation: &mut dyn Operation,
    ) {
        self.content
            .as_widget_mut()
            .operate(&mut tree.children[0], layout, renderer, operation);
    }

    fn update(
        &mut self,
        tree: &mut Tree,
        event: &IcedEvent,
        layout: Layout<'_>,
        cursor: mouse::Cursor,
        renderer: &Renderer,
        clipboard: &mut dyn Clipboard,
        shell: &mut Shell<'_, Message>,
        viewport: &Rectangle,
    ) {
        if !self.active {
            self.content.as_widget_mut().update(
                &mut tree.children[0],
                event,
                layout,
                cursor,
                renderer,
                clipboard,
                shell,
                viewport,
            );
            return;
        }
        if matches!(
            event,
            IcedEvent::Mouse(mouse::Event::ButtonPressed(mouse::Button::Left))
        ) {
            shell.publish((self.on)(Root::Pressed));
        }
        let mut noting = Noting {
            inner: clipboard,
            wrote: false,
        };
        self.content.as_widget_mut().update(
            &mut tree.children[0],
            event,
            layout,
            cursor,
            renderer,
            &mut noting,
            shell,
            viewport,
        );
        match event {
            IcedEvent::Mouse(mouse::Event::ButtonReleased(mouse::Button::Left)) => {
                shell.publish((self.on)(Root::Released));
            }
            _ if is_copy(event) && !noting.wrote => shell.publish((self.on)(Root::Copy)),
            _ => {}
        }
    }

    fn mouse_interaction(
        &self,
        tree: &Tree,
        layout: Layout<'_>,
        cursor: mouse::Cursor,
        viewport: &Rectangle,
        renderer: &Renderer,
    ) -> mouse::Interaction {
        self.content.as_widget().mouse_interaction(
            &tree.children[0],
            layout,
            cursor,
            viewport,
            renderer,
        )
    }

    fn draw(
        &self,
        tree: &Tree,
        renderer: &mut Renderer,
        theme: &Theme,
        style: &renderer::Style,
        layout: Layout<'_>,
        cursor: mouse::Cursor,
        viewport: &Rectangle,
    ) {
        self.content.as_widget().draw(
            &tree.children[0],
            renderer,
            theme,
            style,
            layout,
            cursor,
            viewport,
        );
    }

    fn overlay<'b>(
        &'b mut self,
        tree: &'b mut Tree,
        layout: Layout<'b>,
        renderer: &Renderer,
        viewport: &Rectangle,
        translation: Vector,
    ) -> Option<overlay::Element<'b, Message, Theme, Renderer>> {
        self.content.as_widget_mut().overlay(
            &mut tree.children[0],
            layout,
            renderer,
            viewport,
            translation,
        )
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn text(text: &str) -> BlockText {
        BlockText {
            text: text.to_owned(),
            kind: BlockKind::Text,
            hidden: Vec::new(),
        }
    }

    fn marks(anchor: (usize, usize), focus: (usize, usize)) -> Marks {
        Marks {
            anchor: TextPos::new(anchor.0, anchor.1),
            focus: TextPos::new(focus.0, focus.1),
            dragging: false,
        }
    }

    #[test]
    fn words_are_letters_spaces_or_one_other_character() {
        let line = "hello, wide  world_2 🎉!";
        let word = |offset| {
            let range = word_at(line, offset);
            line.chars()
                .skip(range.start)
                .take(range.len())
                .collect::<String>()
        };
        assert_eq!(word(0), "hello");
        assert_eq!(word(3), "hello");
        assert_eq!(word(5), ",");
        assert_eq!(word(6), " ");
        assert_eq!(word(9), "wide");
        assert_eq!(word(11), "  ");
        assert_eq!(word(15), "world_2");
        assert_eq!(word(21), "🎉");
        // Past the end: the last word.
        assert_eq!(word(99), "!");
        assert_eq!(word_at("", 3), 0..0);
        // A line break is never part of a word of spaces.
        assert_eq!(word_at("a \nb", 1), 1..2);
    }

    #[test]
    fn a_block_is_the_line_of_a_paragraph_or_all_of_the_code() {
        let paragraph = text("first line\nsecond line\nthird");
        assert_eq!(block_at(&paragraph, 3), 0..10);
        assert_eq!(block_at(&paragraph, 10), 0..10);
        assert_eq!(block_at(&paragraph, 11), 11..22);
        assert_eq!(block_at(&paragraph, 30), 23..28);
        let code = BlockText {
            kind: BlockKind::Code,
            ..text("fn main() {\n}")
        };
        assert_eq!(block_at(&code, 4), 0..13);
    }

    #[test]
    fn presses_make_a_caret_a_word_or_a_block() {
        let blocks = [text("one two"), text("three")];
        let at = TextPos::new(0, 5);
        assert_eq!(press(&blocks, at, Clicks::Single), (at, at));
        assert_eq!(
            press(&blocks, at, Clicks::Double),
            (TextPos::new(0, 4), TextPos::new(0, 7))
        );
        assert_eq!(
            press(&blocks, TextPos::new(1, 1), Clicks::Triple),
            (TextPos::new(1, 0), TextPos::new(1, 5))
        );
        // Out of range positions are clamped into the message.
        assert_eq!(
            press(&blocks, TextPos::new(9, 9), Clicks::Single).0,
            TextPos::new(1, 5)
        );
    }

    #[test]
    fn marks_select_the_characters_between_them_in_each_block() {
        let backwards = marks((2, 3), (0, 4));
        assert_eq!(backwards.range(), (TextPos::new(0, 4), TextPos::new(2, 3)));
        assert_eq!(backwards.in_block(0, 10), Some(4..10));
        assert_eq!(backwards.in_block(1, 6), Some(0..6));
        assert_eq!(backwards.in_block(2, 8), Some(0..3));
        assert_eq!(backwards.in_block(3, 8), None);
        // A caret selects nothing.
        assert_eq!(marks((0, 2), (0, 2)).in_block(0, 5), None);
    }

    #[test]
    fn copied_text_joins_blocks_with_one_newline_and_leaves_hidden_spoilers_out() {
        let blocks = [
            text("before secret after"),
            BlockText {
                kind: BlockKind::Code,
                ..text("let x = 1;\n  x")
            },
        ];
        let all = marks((0, 0), (1, 14));
        assert_eq!(
            copied_text(&blocks, &all).map(SelectedText::into_string),
            Some("before secret after\nlet x = 1;\n  x".to_owned())
        );
        let hidden = [BlockText {
            hidden: std::iter::once(7..13).collect(),
            ..text("before secret after")
        }];
        assert_eq!(
            copied_text(&hidden, &marks((0, 0), (0, 19))).map(SelectedText::into_string),
            Some("before  after".to_owned())
        );
        assert_eq!(copied_text(&blocks, &marks((0, 3), (0, 3))), None);
    }

    #[test]
    fn selected_text_and_blocks_keep_their_text_out_of_debug() {
        let text = SelectedText::new("a secret".to_owned());
        assert_eq!(format!("{text:?}"), "SelectedText(8 chars)");
        let block = BlockText {
            text: "a secret".to_owned(),
            kind: BlockKind::Text,
            hidden: Vec::new(),
        };
        assert!(!format!("{block:?}").contains("secret"));
    }

    #[test]
    fn character_and_byte_offsets_convert() {
        let text = "aé🎉b";
        assert_eq!(byte_of(text, 0), 0);
        assert_eq!(byte_of(text, 2), 3);
        assert_eq!(byte_of(text, 4), text.len());
        assert_eq!(chars_before(text, 3), 2);
        assert_eq!(chars_before(text, text.len()), 4);
    }

    fn leaf(first: bool, last: bool, dragging: bool) -> Leaf {
        Leaf {
            block: 1,
            first,
            last,
            marks: Some(Marks {
                dragging,
                ..Marks::default()
            }),
        }
    }

    #[test]
    fn a_press_on_a_link_waits_and_becomes_a_selection_only_when_it_drags() {
        let bounds = Rectangle::new(Point::new(0.0, 100.0), Size::new(200.0, 40.0));
        let hit = |at: Point| (at.x / 10.0) as usize;
        let mut gesture = Gesture::default();
        let at = Point::new(50.0, 110.0);
        assert_eq!(gesture.press(at, TextPos::new(1, 5), true), None);
        // A small move is still a click.
        let still = gesture.moved(
            &leaf(true, true, false),
            Some(Point::new(52.0, 111.0)),
            bounds,
            20,
            &hit,
        );
        assert!(still.is_empty());
        assert_eq!(gesture.release(), Release::Click(at));

        let mut gesture = Gesture::default();
        gesture.press(at, TextPos::new(1, 5), true);
        let dragged = gesture.moved(
            &leaf(true, true, false),
            Some(Point::new(90.0, 110.0)),
            bounds,
            20,
            &hit,
        );
        assert_eq!(
            dragged,
            vec![
                Event::Press {
                    pos: TextPos::new(1, 5),
                    clicks: Clicks::Single
                },
                Event::Drag(TextPos::new(1, 9)),
            ]
        );
        assert_eq!(gesture.release(), Release::Swallow);
    }

    #[test]
    fn a_drag_outside_the_message_clamps_to_its_first_or_last_character() {
        let bounds = Rectangle::new(Point::new(0.0, 100.0), Size::new(200.0, 40.0));
        let hit = |at: Point| (at.x / 10.0) as usize;
        let above = Some(Point::new(150.0, 20.0));
        let below = Some(Point::new(10.0, 300.0));
        let mut gesture = Gesture::default();
        assert_eq!(
            gesture.moved(&leaf(true, false, true), above, bounds, 20, &hit),
            vec![Event::Drag(TextPos::new(1, 0))]
        );
        // Only the first block answers above the message, only the last below it.
        assert!(
            Gesture::default()
                .moved(&leaf(false, true, true), above, bounds, 20, &hit)
                .is_empty()
        );
        assert_eq!(
            Gesture::default().moved(&leaf(false, true, true), below, bounds, 20, &hit),
            vec![Event::Drag(TextPos::new(1, 20))]
        );
        // Beside the block, the line's end.
        assert_eq!(
            Gesture::default().moved(
                &leaf(false, false, true),
                Some(Point::new(900.0, 120.0)),
                bounds,
                20,
                &hit
            ),
            vec![Event::Drag(TextPos::new(1, 20))]
        );
        // Without a drag, moves say nothing.
        assert!(
            Gesture::default()
                .moved(&leaf(true, true, false), above, bounds, 20, &hit)
                .is_empty()
        );
    }
}
