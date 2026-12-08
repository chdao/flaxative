//! The composer's live Markdown highlighting (`fork:fluxer_app/src/features/lexical/composer/
//! ComposerMarkdownHighlight.ts`, `markdownSpans.ts`): the syntax keeps its characters and
//! takes the format of what it marks (bold, italic, code, a heading, subtext, a link), and the
//! mention spans the store knows of are drawn in `--text-link` (`@name`, `#name`, `:name:`; the
//! original's atomic pills are a divergence, spec §15).
//!
//! iced's editor formats text by colour and font only, so underline, strikethrough and
//! spoilers keep their markers and the plain look; code is the monospace font without the
//! original's background.
//!
//! A bio ([`Flavor::Bio`], #1098 spec §5.9) has no heading, subtext or code-fence look, as a
//! rendered bio has none of them (`RESTRICTED_USER_BIO_FLAGS`); bold, italic, inline code,
//! links and the spans keep theirs.

use std::ops::Range;

use iced::Font;
use iced::advanced::text::highlighter::{self, Format};

use crate::theme::Theme;
use crate::theme::fonts::{FONT_MONO, FONT_SANS_BOLD, FONT_SANS_ITALIC};

/// What part of a line looks like.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash)]
#[allow(clippy::struct_excessive_bools, reason = "independent formats")]
pub struct Style {
    pub bold: bool,
    pub italic: bool,
    pub code: bool,
    pub link: bool,
    pub mention: bool,
    /// `-# ` subtext: muted.
    pub subtext: bool,
}

impl Style {
    fn is_plain(self) -> bool {
        self == Self::default()
    }
}

/// Which Markdown the text is: what its look follows.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash)]
pub enum Flavor {
    /// A message: every format the composer draws.
    #[default]
    Message,
    /// A bio: no heading, subtext or code-fence look.
    Bio,
}

/// The spans to draw in `--text-link`, by line: `(line, byte range in the line)`, and the
/// text's [`Flavor`].
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Settings {
    pub mentions: Vec<(usize, Range<usize>)>,
    pub flavor: Flavor,
}

impl Settings {
    /// The mention spans of `text` (byte ranges into it) by line.
    #[must_use]
    pub fn from_spans(text: &str, spans: impl IntoIterator<Item = Range<usize>>) -> Self {
        let mut mentions = Vec::new();
        for span in spans {
            if span.end > text.len() || span.start >= span.end {
                continue;
            }
            let before = &text[..span.start];
            let line = before.matches('\n').count();
            let start = before
                .rfind('\n')
                .map_or(span.start, |at| span.start - at - 1);
            mentions.push((line, start..start + (span.end - span.start)));
        }
        Self {
            mentions,
            flavor: Flavor::Message,
        }
    }
}

/// The composer's highlighter: one line at a time, remembering for each line whether it
/// starts inside a code fence.
#[derive(Debug)]
pub struct Markdown {
    settings: Settings,
    current: usize,
    /// Whether each line up to `current` starts inside a ```` ``` ```` fence.
    fence: Vec<bool>,
}

impl iced::advanced::text::Highlighter for Markdown {
    type Settings = Settings;
    type Highlight = Style;
    type Iterator<'a> = std::vec::IntoIter<(Range<usize>, Style)>;

    fn new(settings: &Self::Settings) -> Self {
        Self {
            settings: settings.clone(),
            current: 0,
            fence: vec![false],
        }
    }

    fn update(&mut self, new_settings: &Self::Settings) {
        self.settings = new_settings.clone();
        self.change_line(0);
    }

    fn change_line(&mut self, line: usize) {
        self.current = self.current.min(line);
        self.fence.truncate(self.current + 1);
        if self.fence.is_empty() {
            self.fence.push(false);
        }
    }

    fn highlight_line(&mut self, line: &str) -> Self::Iterator<'_> {
        let index = self.current;
        let in_fence = self.fence.get(index).copied().unwrap_or(false);
        let mentions: Vec<Range<usize>> = self
            .settings
            .mentions
            .iter()
            .filter(|(at, _)| *at == index)
            .map(|(_, range)| range.clone())
            .collect();
        let (spans, after) = flavored_line_spans(line, in_fence, &mentions, self.settings.flavor);
        self.fence.truncate(index + 1);
        self.fence.push(after);
        self.current = index + 1;
        spans.into_iter()
    }

    fn current_line(&self) -> usize {
        self.current
    }
}

/// How a [`Style`] is drawn.
#[must_use]
pub fn to_format(style: &Style, theme: &Theme) -> Format<Font> {
    let colors = theme.colors();
    let color = if style.link || style.mention {
        Some(colors.text_link)
    } else if style.subtext {
        Some(colors.text_primary_muted)
    } else {
        None
    };
    let font = if style.code {
        Some(FONT_MONO)
    } else if style.bold {
        Some(FONT_SANS_BOLD)
    } else if style.italic {
        Some(FONT_SANS_ITALIC)
    } else {
        None
    };
    highlighter::Format { color, font }
}

/// The styled ranges of `line` (byte ranges, in order, plain text left out) and whether the
/// next line starts inside a code fence, for a message.
#[must_use]
pub fn line_spans(
    line: &str,
    in_fence: bool,
    mentions: &[Range<usize>],
) -> (Vec<(Range<usize>, Style)>, bool) {
    flavored_line_spans(line, in_fence, mentions, Flavor::Message)
}

/// [`line_spans`] for a text of `flavor`. A bio never enters a code fence and has no heading
/// or subtext look.
#[must_use]
pub fn flavored_line_spans(
    line: &str,
    in_fence: bool,
    mentions: &[Range<usize>],
    flavor: Flavor,
) -> (Vec<(Range<usize>, Style)>, bool) {
    let message = flavor == Flavor::Message;
    let in_fence = in_fence && message;
    let mut styles = vec![Style::default(); line.len()];
    let fence_line = message && line.trim_start().starts_with("```");
    let after = if fence_line {
        // A line with an opening and a closing marker leaves the state as it was.
        in_fence ^ (line.matches("```").count() % 2 == 1)
    } else {
        in_fence
    };
    if in_fence || fence_line {
        for style in &mut styles {
            style.code = true;
        }
        return (merge(line, &styles), after);
    }

    // Block prefixes.
    let trimmed = line.trim_start_matches("> ").trim_start_matches(">>> ");
    let prefix = line.len() - trimmed.len();
    if !message {
        // A bio's block prefixes are plain text.
    } else if trimmed.starts_with("# ") || trimmed.starts_with("## ") || trimmed.starts_with("### ")
    {
        for style in &mut styles[prefix..] {
            style.bold = true;
        }
    } else if trimmed.starts_with("-# ") {
        for style in &mut styles[prefix..] {
            style.subtext = true;
        }
    }

    // Code spans first: nothing inside them is Markdown.
    let mut code = vec![false; line.len()];
    for range in pairs(line, "`", &code.clone()) {
        for at in range {
            code[at] = true;
            styles[at].code = true;
        }
    }
    for range in pairs(line, "**", &code) {
        for at in range {
            styles[at].bold = true;
        }
    }
    // `*` and `_` alone (not part of `**` or `__`).
    let mut doubled = code.clone();
    for marker in ["**", "__"] {
        for (at, _) in line.match_indices(marker) {
            for slot in &mut doubled[at..at + 2] {
                *slot = true;
            }
        }
    }
    for marker in ["*", "_"] {
        for range in pairs(line, marker, &doubled) {
            for at in range {
                styles[at].italic = true;
            }
        }
    }
    for range in links(line) {
        for at in range {
            if !code[at] {
                styles[at].link = true;
            }
        }
    }
    for range in mentions {
        let end = range.end.min(line.len());
        for style in styles.iter_mut().take(end).skip(range.start) {
            style.mention = true;
        }
    }
    (merge(line, &styles), after)
}

/// The ranges from an opening `marker` to its closing one (both included), left to right,
/// skipping markers at positions `blocked`.
fn pairs(line: &str, marker: &str, blocked: &[bool]) -> Vec<Range<usize>> {
    let positions: Vec<usize> = line
        .match_indices(marker)
        .map(|(at, _)| at)
        .filter(|at| !blocked[*at])
        .collect();
    // Overlapping matches of a repeated character (`***`) are taken greedily.
    let mut taken: Vec<usize> = Vec::new();
    for at in positions {
        if taken.last().is_none_or(|last| at >= last + marker.len()) {
            taken.push(at);
        }
    }
    taken
        .as_chunks::<2>()
        .0
        .iter()
        .filter(|[open, close]| *close > open + marker.len())
        .map(|[open, close]| *open..close + marker.len())
        .collect()
}

/// `http://` and `https://` URLs up to the next whitespace.
fn links(line: &str) -> Vec<Range<usize>> {
    let mut ranges = Vec::new();
    let mut from = 0;
    while let Some(found) = ["https://", "http://"]
        .iter()
        .filter_map(|scheme| line[from..].find(scheme).map(|at| from + at))
        .min()
    {
        let end = line[found..]
            .find(char::is_whitespace)
            .map_or(line.len(), |at| found + at);
        ranges.push(found..end);
        from = end;
    }
    ranges
}

/// Runs of equal, non-plain styles as ranges on character boundaries.
fn merge(line: &str, styles: &[Style]) -> Vec<(Range<usize>, Style)> {
    let mut spans: Vec<(Range<usize>, Style)> = Vec::new();
    for (at, _) in line.char_indices() {
        let style = styles[at];
        let end = line[at..]
            .chars()
            .next()
            .map_or(at + 1, |c| at + c.len_utf8());
        match spans.last_mut() {
            Some((range, last)) if *last == style && range.end == at => range.end = end,
            _ => spans.push((at..end, style)),
        }
    }
    spans.retain(|(_, style)| !style.is_plain());
    spans
}

#[cfg(test)]
mod tests {
    use super::*;

    fn styled(line: &str, in_fence: bool) -> Vec<(&str, Style)> {
        line_spans(line, in_fence, &[])
            .0
            .into_iter()
            .map(|(range, style)| (&line[range], style))
            .collect()
    }

    #[test]
    fn bold_italic_and_code_keep_their_markers() {
        let bold = Style {
            bold: true,
            ..Style::default()
        };
        let italic = Style {
            italic: true,
            ..Style::default()
        };
        let code = Style {
            code: true,
            ..Style::default()
        };
        assert_eq!(
            styled("a **b** *c* `**d**`", false),
            vec![("**b**", bold), ("*c*", italic), ("`**d**`", code)]
        );
    }

    #[test]
    fn fences_span_lines() {
        let (_, after) = line_spans("```rust", false, &[]);
        assert!(after);
        let (spans, after) = line_spans("let x = 1;", true, &[]);
        assert!(after);
        assert!(spans.iter().all(|(_, style)| style.code));
        let (_, after) = line_spans("```", true, &[]);
        assert!(!after);
    }

    #[test]
    fn links_and_mentions_are_link_coloured() {
        let (spans, _) = line_spans(
            "hi @ada see https://x.y/z ok",
            false,
            &[Range { start: 3, end: 7 }],
        );
        let texts: Vec<_> = spans
            .iter()
            .map(|(range, _)| &"hi @ada see https://x.y/z ok"[range.clone()])
            .collect();
        assert_eq!(texts, vec!["@ada", "https://x.y/z"]);
    }

    #[test]
    fn settings_split_spans_by_line() {
        let settings = Settings::from_spans("one\ntwo @ada", [Range { start: 8, end: 12 }]);
        assert_eq!(settings.mentions, vec![(1, 4..8)]);
    }
}
