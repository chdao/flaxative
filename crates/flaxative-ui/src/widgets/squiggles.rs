//! The misspelled words' wavy underlines (i18n spec §8.5): a transparent layer stacked over a
//! text area, as its placeholder is ([`Metrics::with_placeholder_marked`]).
//!
//! The layer lays the same text out as a paragraph, with the text area's fonts (the
//! highlighter's: bold, italic, code), size, line height and width, asks the paragraph for the
//! bounds of each misspelled range, and draws a wavy line under each in `--status-danger`.
//! The paragraph wraps as iced's editor does (both are `cosmic-text` buffers with the same
//! attributes; `tests/squiggles.rs` checks it over 200 drafts with bold, code and emoji). It
//! takes no input: a press goes to the text area under it.
//!
//! The editor's scroll offset is its own, so a text taller than its box (the editor scrolls
//! inside it) is not marked rather than marked in the wrong place.

use std::ops::Range;

use iced::advanced::text::{self, Alignment, LineHeight, Shaping, Span, Text, Wrapping};
use iced::advanced::widget::{Tree, tree};
use iced::advanced::{Layout, Widget, layout, renderer};
use iced::{Font, Length, Pixels, Rectangle, Size, mouse};

use crate::Element;
use crate::theme::Theme;
use crate::theme::fonts::FONT_SANS;
use crate::widgets::composer::{Highlight, Metrics};

/// The wave's period, in pixels.
pub const PERIOD: f32 = 4.0;
/// From its top to its bottom.
pub const AMPLITUDE: f32 = 2.0;
/// The line's thickness.
pub const THICKNESS: f32 = 1.0;

/// The fonts `highlight` gives the parts of `text` (byte ranges, in order; the rest is in the
/// text area's own font), as the editor's highlighting draws them.
pub fn fonts<H: text::Highlighter>(
    text: &str,
    highlight: &Highlight<H>,
    theme: &Theme,
) -> Vec<(Range<usize>, Font)> {
    let (settings, format) = highlight;
    let mut highlighter = H::new(settings);
    let mut fonts = Vec::new();
    let mut offset = 0;
    for line in text.split('\n') {
        for (range, style) in highlighter.highlight_line(line) {
            if let Some(font) = format(&style, theme).font
                && range.start < range.end
                && range.end <= line.len()
            {
                fonts.push((offset + range.start..offset + range.end, font));
            }
        }
        offset += line.len() + 1;
    }
    fonts
}

/// `text` cut where a font or a mark starts or ends: each piece's range, font and mark.
fn pieces(
    text: &str,
    ranges: &[Range<usize>],
    fonts: &[(Range<usize>, Font)],
) -> Vec<(Range<usize>, Font, Option<usize>)> {
    let mut cuts: Vec<usize> = vec![0, text.len()];
    for range in ranges.iter().chain(fonts.iter().map(|(range, _)| range)) {
        cuts.extend([range.start.min(text.len()), range.end.min(text.len())]);
    }
    cuts.retain(|at| text.is_char_boundary(*at));
    cuts.sort_unstable();
    cuts.dedup();
    cuts.windows(2)
        .map(|pair| {
            let (start, end) = (pair[0], pair[1]);
            let font = fonts
                .iter()
                .rev()
                .find(|(range, _)| range.start <= start && end <= range.end)
                .map_or(FONT_SANS, |(_, font)| *font);
            let mark = ranges
                .iter()
                .position(|range| range.start <= start && end <= range.end);
            (start..end, font, mark)
        })
        .collect()
}

/// How `text` is laid out in a text area of `metrics` `width` wide, its parts in `fonts`: the
/// bounds of each of `ranges` (one rectangle per line it is on, relative to the text's top
/// left) and the height of the whole text.
pub fn bounds<P: text::Paragraph<Font = Font>>(
    text: &str,
    ranges: &[Range<usize>],
    fonts: &[(Range<usize>, Font)],
    metrics: Metrics,
    width: f32,
) -> (Vec<Vec<Rectangle>>, f32) {
    let pieces = pieces(text, ranges, fonts);
    let spans: Vec<Span<'_, (), Font>> = pieces
        .iter()
        .map(|(range, font, _)| Span::new(&text[range.clone()]).font(*font))
        .collect();
    let paragraph = P::with_spans(Text {
        content: spans.as_slice(),
        bounds: Size::new(width, f32::INFINITY),
        size: Pixels(metrics.size),
        line_height: LineHeight::Absolute(Pixels(metrics.line_height)),
        font: FONT_SANS,
        align_x: Alignment::Default,
        align_y: iced::alignment::Vertical::Top,
        shaping: Shaping::Advanced,
        wrapping: Wrapping::default(),
    });
    let mut marks = vec![Vec::<Rectangle>::new(); ranges.len()];
    for (index, (_, _, mark)) in pieces.iter().enumerate() {
        let Some(mark) = mark else { continue };
        for rectangle in paragraph.span_bounds(index) {
            let lines = &mut marks[*mark];
            match lines.last_mut() {
                // The next piece of the word on the same line.
                Some(last)
                    if (last.y - rectangle.y).abs() < 0.5
                        && (last.x + last.width - rectangle.x).abs() < 0.5 =>
                {
                    last.width += rectangle.width;
                }
                _ => lines.push(rectangle),
            }
        }
    }
    (marks, paragraph.min_bounds().height)
}

/// The wave under a word whose line box is `line` (relative to the layer), for text of
/// `size`: the quads it is drawn with.
#[must_use]
pub fn wave(line: Rectangle, size: f32) -> Vec<Rectangle> {
    // Just under the glyphs' box, inside the line's, on whole pixels so it stays crisp.
    let top = (line.y + f32::midpoint(line.height, size) + 1.0)
        .min(line.y + line.height - AMPLITUDE - THICKNESS)
        .max(line.y)
        .round();
    let steps = line.width.floor().max(0.0);
    let mut quads = Vec::new();
    let mut x = 0.0;
    while x < steps {
        let phase = (x % PERIOD) / PERIOD;
        let rise = if phase < 0.5 {
            phase * 2.0
        } else {
            2.0 - phase * 2.0
        };
        quads.push(Rectangle {
            x: (line.x + x).round(),
            y: top + (AMPLITUDE * rise).round(),
            width: 1.0,
            height: THICKNESS,
        });
        x += 1.0;
    }
    quads
}

/// The layer of `text`'s misspelled `ranges` over a text area of `metrics`, highlighted by
/// `highlight`; nothing when there are none.
pub fn squiggles<'a, M: 'a, H: text::Highlighter>(
    text: &str,
    ranges: &[Range<usize>],
    highlight: &Highlight<H>,
    metrics: Metrics,
) -> Element<'a, M> {
    let fonts = fonts::<H>(text, highlight, &crate::theme::view_theme());
    Element::new(Squiggles {
        text: text.to_owned(),
        ranges: ranges.to_vec(),
        fonts,
        metrics,
    })
}

struct Squiggles {
    text: String,
    ranges: Vec<Range<usize>>,
    fonts: Vec<(Range<usize>, Font)>,
    metrics: Metrics,
}

/// What the layer laid out: the text, its marks and fonts, and the width.
#[derive(PartialEq)]
struct Laid {
    text: String,
    ranges: Vec<Range<usize>>,
    fonts: Vec<(Range<usize>, Font)>,
    width: u32,
}

/// What the layer keeps between frames: what it laid out last and the bounds it found.
#[derive(Default)]
struct State {
    key: Option<Laid>,
    lines: Vec<Rectangle>,
    height: f32,
}

impl<M, R> Widget<M, Theme, R> for Squiggles
where
    R: text::Renderer<Font = Font>,
{
    fn tag(&self) -> tree::Tag {
        tree::Tag::of::<State>()
    }

    fn state(&self) -> tree::State {
        tree::State::new(State::default())
    }

    fn size(&self) -> Size<Length> {
        Size::new(Length::Fill, Length::Fill)
    }

    fn layout(&mut self, tree: &mut Tree, _renderer: &R, limits: &layout::Limits) -> layout::Node {
        let size = limits.width(Length::Fill).height(Length::Fill).max();
        let state = tree.state.downcast_mut::<State>();
        let key = Laid {
            text: self.text.clone(),
            ranges: self.ranges.clone(),
            fonts: self.fonts.clone(),
            width: size.width.to_bits(),
        };
        if state.key.as_ref() != Some(&key) {
            let (marks, height) = bounds::<R::Paragraph>(
                &self.text,
                &self.ranges,
                &self.fonts,
                self.metrics,
                size.width,
            );
            state.lines = marks.into_iter().flatten().collect();
            state.height = height;
            state.key = Some(key);
        }
        layout::Node::new(size)
    }

    fn draw(
        &self,
        tree: &Tree,
        renderer: &mut R,
        theme: &Theme,
        _style: &renderer::Style,
        layout: Layout<'_>,
        _cursor: mouse::Cursor,
        _viewport: &Rectangle,
    ) {
        let state = tree.state.downcast_ref::<State>();
        let bounds = layout.bounds();
        let room = bounds.height - 2.0 * self.metrics.padding_y;
        // Taller than the box: the editor scrolls, and its offset is its own.
        if state.lines.is_empty() || state.height > room + 0.5 {
            return;
        }
        let color = theme.colors().status_danger;
        let origin = iced::Vector::new(bounds.x, bounds.y + self.metrics.padding_y);
        renderer.with_layer(bounds, |renderer| {
            for line in &state.lines {
                for quad in wave(*line + origin, self.metrics.size) {
                    renderer.fill_quad(
                        renderer::Quad {
                            bounds: quad,
                            ..renderer::Quad::default()
                        },
                        color,
                    );
                }
            }
        });
    }
}
