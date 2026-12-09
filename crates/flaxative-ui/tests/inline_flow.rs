//! The inline-flow widget (text runs and fixed boxes on shared lines) and what `rich_text`
//! makes of emoji (Text chat 8, spec §7). Layout is a pure function of the run shapes, a
//! width and a text measure, so it is tested with a fixed-width measure; rich text is tested
//! on its span model, runs and URLs.

use std::collections::BTreeSet;

use flaxative_ui::theme::fonts::FONT_SANS;
use flaxative_ui::widgets::emoji::{EmojiRef, INLINE_SIZE, JUMBO_SIZE};
use flaxative_ui::widgets::inline_flow::{
    FlowLayout, FragmentKind, LayoutCache, Shape, baseline_offset, layout,
};
use flaxative_ui::widgets::rich_text::{self, RenderCtx, SpanModel, parse_message, spans};
use fluxer_markdown_parser::Node;
use fluxer_proto::{Endpoints, Snowflake, WellKnown};
use iced::{Color, Font};
use time::UtcOffset;

const WELL_KNOWN: &str = include_str!("../../../fixtures/rest/well_known.json");

/// Every character is 8 px wide, whatever the font and size.
fn fixed(text: &str, _font: Font, _size: f32) -> f32 {
    8.0 * text.chars().count() as f32
}

fn text(text: &str) -> Shape<'_> {
    Shape::Text {
        text,
        font: FONT_SANS,
        size: 16.0,
        padding: 0.0,
    }
}

fn emoji_box() -> Shape<'static> {
    Shape::Box {
        width: 24.0,
        height: 24.0,
        baseline_shift: 6.4,
    }
}

fn run(shapes: &[Shape<'_>], width: f32) -> FlowLayout {
    layout(shapes, width, 22.0, 16.0, &mut fixed)
}

/// The text each line shows, boxes as `[]`.
fn lines(shapes: &[Shape<'_>], flow: &FlowLayout) -> Vec<String> {
    let mut out = vec![String::new(); flow.lines];
    for fragment in &flow.fragments {
        let line = &mut out[fragment.line];
        match (&fragment.kind, &shapes[fragment.run]) {
            (FragmentKind::Text, Shape::Text { text, .. }) => {
                line.push_str(&text[fragment.range.clone()]);
            }
            _ => line.push_str("[]"),
        }
    }
    out
}

#[test]
fn wraps_text_and_boxes_at_width() {
    // "hello " is 48 px, "world " 48, the box 24: 100 px holds "hello world" but not the box.
    let shapes = [text("hello world "), emoji_box(), text(" again and again")];
    let flow = run(&shapes, 100.0);
    assert_eq!(
        lines(&shapes, &flow),
        vec!["hello world ", "[] again ", "and again"]
    );
    for fragment in &flow.fragments {
        assert!(
            fragment.bounds.x + fragment.bounds.width <= 100.0 + 8.0 * 1.0,
            "{fragment:?} overflows (one trailing space may hang)"
        );
    }
    // A forced break starts a new line even when there is room.
    let shapes = [text("a"), Shape::Break, text("b")];
    assert_eq!(lines(&shapes, &run(&shapes, 500.0)), vec!["a", "b"]);
    // A newline inside a text run is a break too.
    let shapes = [text("a\nb")];
    assert_eq!(lines(&shapes, &run(&shapes, 500.0)), vec!["a", "b"]);
    // A word longer than the width is cut where it overflows (`overflow-wrap: break-word`).
    let shapes = [text("abcdefghij")];
    assert_eq!(lines(&shapes, &run(&shapes, 40.0)), vec!["abcde", "fghij"]);
    // CJK text breaks between characters.
    let shapes = [text("日本語の文章")];
    assert_eq!(
        lines(&shapes, &run(&shapes, 24.0)),
        vec!["日本語", "の文章"]
    );
}

#[test]
fn box_baseline_aligns_with_text() {
    let shapes = [text("hi "), emoji_box(), text(" there")];
    let flow = run(&shapes, 500.0);
    assert_eq!(flow.lines, 1);
    let text_fragment = &flow.fragments[0];
    let box_fragment = flow
        .fragments
        .iter()
        .find(|f| f.kind == FragmentKind::Box)
        .expect("the box");
    let baseline = text_fragment.bounds.y + baseline_offset(22.0, 16.0);
    // `vertical-align: -0.4em`: the box's bottom is 6.4 px under the text's baseline.
    let bottom = box_fragment.bounds.y + box_fragment.bounds.height;
    assert!(
        (bottom - (baseline + 6.4)).abs() < 0.01,
        "{bottom} vs {baseline}"
    );
    // The line grows to hold the box: 24 px, the text sitting lower than at the top.
    assert!(
        (flow.size.height - 24.0).abs() < 0.01,
        "{}",
        flow.size.height
    );
    assert!(box_fragment.bounds.y.abs() < 0.01);
    // Jumbo boxes (3 rem) make a 48 px line.
    let jumbo = [Shape::Box {
        width: 48.0,
        height: 48.0,
        baseline_shift: 6.4,
    }];
    assert!((run(&jumbo, 500.0).size.height - 48.0).abs() < 0.01);
}

#[test]
fn layout_cached_per_width() {
    let shapes = [text("hello world "), emoji_box(), text(" again")];
    let measured = std::cell::Cell::new(0usize);
    let mut measure = |t: &str, f: Font, s: f32| {
        measured.set(measured.get() + 1);
        fixed(t, f, s)
    };
    let mut cache = LayoutCache::default();
    let first = cache
        .layout(&shapes, 100.0, 22.0, 16.0, &mut measure)
        .clone();
    assert_eq!(cache.computations(), 1);
    let again = cache
        .layout(&shapes, 100.0, 22.0, 16.0, &mut measure)
        .clone();
    assert_eq!(cache.computations(), 1, "same width: no new layout");
    assert_eq!(first, again);
    let wide = cache
        .layout(&shapes, 500.0, 22.0, 16.0, &mut measure)
        .clone();
    assert_eq!(cache.computations(), 2);
    assert_eq!(wide.lines, 1);
    let words_measured = measured.get();
    cache.layout(&shapes, 60.0, 22.0, 16.0, &mut measure);
    assert_eq!(
        measured.get(),
        words_measured,
        "a new width reuses the measured words"
    );
}

static NONE: BTreeSet<usize> = BTreeSet::new();

fn name(id: Snowflake) -> String {
    format!("user{}", id.0)
}

fn no_color(_: Snowflake) -> Option<Color> {
    None
}

fn ctx() -> RenderCtx<'static> {
    RenderCtx {
        resolve_user: &name,
        resolve_channel: &name,
        resolve_role: &name,
        resolve_role_color: &no_color,
        revealed_spoilers: &NONE,
        utc_offset: UtcOffset::UTC,
        now_unix: 0,
        emoji: None,
        animate_emoji: false,
        display: Default::default(),
    }
}

fn emoji_spans(content: &str) -> Vec<SpanModel> {
    spans(&parse_message(content), &ctx())
        .into_iter()
        .filter(|span| span.emoji.is_some())
        .collect()
}

#[test]
fn custom_and_unicode_emoji_become_boxes() {
    let found = emoji_spans("hi 👍 and <:blob:1533494601170563073> <a:dance:42>");
    let refs: Vec<EmojiRef> = found.into_iter().filter_map(|span| span.emoji).collect();
    assert_eq!(
        refs,
        vec![
            EmojiRef::Unicode("👍".to_owned()),
            EmojiRef::Custom {
                id: Snowflake(1_533_494_601_170_563_073),
                name: "blob".to_owned(),
                animated: false,
            },
            EmojiRef::Custom {
                id: Snowflake(42),
                name: "dance".to_owned(),
                animated: true,
            },
        ]
    );
    // In the flow, each is a box of 1.5 em next to the text runs.
    let all = spans(&parse_message("hi 👍 there"), &ctx());
    let shapes = rich_text::flow_shapes(&all, false);
    assert!(matches!(shapes[0], Shape::Text { text: "hi ", .. }));
    assert!(matches!(
        shapes[1],
        Shape::Box { width, height, .. } if width == INLINE_SIZE && height == INLINE_SIZE
    ));
    assert!(matches!(shapes[2], Shape::Text { text: " there", .. }));
    let only = spans(&parse_message("👍"), &ctx());
    let jumbo = rich_text::flow_shapes(&only, true);
    assert!(matches!(
        jumbo[0],
        Shape::Box { width, .. } if width == JUMBO_SIZE
    ));
}

#[test]
fn shortcode_in_text_becomes_emoji_node() {
    let nodes = parse_message("good :thumbsup: :thumbsup::skin-tone-3: :not_an_emoji:");
    let emoji: Vec<(String, String)> = nodes
        .iter()
        .filter_map(|node| match node {
            Node::Emoji {
                kind:
                    fluxer_markdown_parser::ast::EmojiKind::Standard {
                        raw, codepoints, ..
                    },
            } => Some((raw.clone(), codepoints.clone())),
            _ => None,
        })
        .collect();
    assert_eq!(
        emoji,
        vec![
            ("👍".to_owned(), "1f44d".to_owned()),
            ("👍🏽".to_owned(), "1f44d-1f3fd".to_owned()),
        ]
    );
    // Unicode emoji typed as text are emoji nodes as well, with their Twemoji code points;
    // ©, ™ and ® stay text, as in the web app.
    let nodes = parse_message("I ❤️ it ©");
    assert!(nodes.iter().any(|node| matches!(
        node,
        Node::Emoji { kind: fluxer_markdown_parser::ast::EmojiKind::Standard { codepoints, .. } }
            if codepoints == "2764"
    )));
    let text: String = nodes
        .iter()
        .filter_map(|node| match node {
            Node::Text { content } => Some(content.as_str()),
            _ => None,
        })
        .collect();
    assert!(text.contains('©'), "{nodes:?}");
}

#[test]
fn jumbo_only_for_emoji_only_messages() {
    assert!(rich_text::is_jumbo(&parse_message("👍")));
    assert!(rich_text::is_jumbo(&parse_message("👍 🎉  :smile:")));
    assert!(rich_text::is_jumbo(&parse_message("<:blob:1>")));
    assert!(!rich_text::is_jumbo(&parse_message("👍 nice")));
    assert!(!rich_text::is_jumbo(&parse_message("**👍**")));
    assert!(!rich_text::is_jumbo(&parse_message("plain")));
    assert!(!rich_text::is_jumbo(&parse_message("")));
    assert!(rich_text::is_jumbo(&parse_message(&"👍".repeat(30))));
    assert!(!rich_text::is_jumbo(&parse_message(&"👍".repeat(31))));
}

fn endpoints() -> Endpoints {
    serde_json::from_str::<WellKnown>(WELL_KNOWN)
        .expect("well_known fixture")
        .endpoints
}

#[test]
fn wanted_lists_twemoji_and_custom_urls() {
    let urls: Vec<String> = rich_text::wanted(
        &parse_message("hi 👍 <:blob:7> > quoted ❤️ <a:dance:42>"),
        &endpoints(),
    )
    .into_iter()
    .map(|url| url.to_string())
    .collect();
    assert_eq!(
        urls,
        vec![
            "https://fluxer.forked.io/emoji/1f44d.svg?v=2",
            "https://fluxer.forked.io/media/emojis/7.webp?size=128",
            "https://fluxer.forked.io/emoji/2764.svg?v=2",
            "https://fluxer.forked.io/media/emojis/42.webp?size=128",
        ]
    );
    // Jumbo custom emoji ask for the enlarged rung.
    let jumbo: Vec<String> = rich_text::wanted(&parse_message("<:blob:7>"), &endpoints())
        .into_iter()
        .map(|url| url.to_string())
        .collect();
    assert_eq!(
        jumbo,
        vec!["https://fluxer.forked.io/media/emojis/7.webp?size=240"]
    );
}

#[test]
fn mention_pill_has_background() {
    let all = spans(&parse_message("hey <@1> 👍"), &ctx());
    let pill = all
        .iter()
        .find(|span| span.text == "@user1")
        .expect("the mention");
    assert!(pill.background.is_some());
    // In the flow the pill is one unbreakable text run with its padding.
    let shapes = rich_text::flow_shapes(&all, false);
    assert!(shapes.iter().any(|shape| matches!(
        shape,
        Shape::Text { text: "@user1", padding, .. } if *padding > 0.0
    )));
}

/// #655: a channel mention whose name has an emoji is drawn as one box with the emoji as an
/// image, and so is a user mention (#1566, the box opens its menu and popout); a name
/// without emoji stays a text pill.
#[test]
fn channel_pill_with_emoji_is_a_box() {
    fn channel(id: Snowflake) -> String {
        if id.0 == 2 {
            "\u{1F4AC} general".to_owned()
        } else {
            "general".to_owned()
        }
    }
    fn user(_: Snowflake) -> String {
        "\u{1F389} ada".to_owned()
    }
    let ctx = RenderCtx {
        resolve_channel: &channel,
        resolve_user: &user,
        ..ctx()
    };
    let all = spans(&parse_message("see <#2> and <#3>, ask <@1>"), &ctx);
    let find = |text: &str| {
        all.iter()
            .find(|span| span.text == text)
            .unwrap_or_else(|| panic!("{text:?} in {all:?}"))
    };
    assert!(rich_text::emoji_pill(find("#\u{1F4AC} general")));
    assert!(!rich_text::emoji_pill(find("#general")));
    assert!(rich_text::emoji_pill(find("@\u{1F389} ada")));
    assert!(!rich_text::emoji_pill(find("see ")));
}

/// A custom emoji token makes a box of a channel's mention pill only (a channel's name may
/// hold one); a user's or a role's name shows the token as text, as the web app does.
#[test]
fn only_a_channel_pill_draws_a_custom_emoji() {
    fn channel(_: Snowflake) -> String {
        "<:wave:9> lobby".to_owned()
    }
    fn user(_: Snowflake) -> String {
        "<:wave:9> ada".to_owned()
    }
    fn role(_: Snowflake) -> String {
        "<:wave:9> mods".to_owned()
    }
    let ctx = RenderCtx {
        resolve_channel: &channel,
        resolve_user: &user,
        resolve_role: &role,
        ..ctx()
    };
    let all = spans(&parse_message("<#2> <@1> <@&3>"), &ctx);
    let find = |text: &str| {
        all.iter()
            .find(|span| span.text == text)
            .unwrap_or_else(|| panic!("{text:?} in {all:?}"))
    };
    let channel_pill = find("#<:wave:9> lobby");
    assert!(channel_pill.channel);
    assert!(rich_text::emoji_pill(channel_pill));
    assert!(!rich_text::emoji_pill(find("@<:wave:9> ada")));
    assert!(!rich_text::emoji_pill(find("@<:wave:9> mods")));
}

/// The texts of the devserver's generated history (`fluxer-devserver`'s `DEFAULT_CONTENTS`),
/// which the `basic` scenario's 120 messages of #general cycle through. Only the spike uses it,
/// and the spike needs a renderer, which the Windows runner has not got.
const BASIC_CONTENTS: [&str; 8] = [
    "Morning! Anything new on the native client?",
    "The gateway reconnect logic survived a whole night of flaky wifi.",
    "Nice. Does it resume or identify again?",
    "Resume, unless the session timed out. **Zero** missed messages so far.",
    "I'll test the `--devserver` scenario after lunch.",
    "Scrolling back through history feels instant now.",
    "Remember to update the parity list when a setting lands.",
    "Sounds good, talk later.",
];

fn percentile(sorted: &[std::time::Duration], p: f64) -> std::time::Duration {
    let index = ((sorted.len() - 1) as f64 * p).round() as usize;
    sorted[index]
}

/// Spike of Text chat 8 (`docs/superpowers/research/2026-11-12-textchat-spikes.md` §1): the
/// cost of laying out the `basic` scenario's 120 messages with iced's real text measure,
/// cold (every word shaped) and at a new width (words reused), against shaping the whole
/// paragraph once as iced's `rich_text` does. Prints its numbers; run with
/// `cargo test --release -p flaxative-ui --test inline_flow spike -- --ignored --nocapture`.
#[test]
#[ignore = "a measurement, not a check; see the spike notes"]
fn spike_layout_cost() {
    use std::time::{Duration, Instant};

    use flaxative_ui::widgets::inline_flow::measure_text;
    use iced::advanced::text::Paragraph as _;

    {
        let mut fonts = iced::advanced::graphics::text::font_system()
            .write()
            .expect("the font system");
        for font in flaxative_ui::theme::fonts::load() {
            fonts.load_font(font);
        }
    }
    type MakeContent = fn(&str) -> String;
    let variants: [(&str, MakeContent); 4] = [
        ("plain", |text| text.to_owned()),
        ("with emoji", |text| {
            format!("{text} 🎉 :thumbsup: <:blob:7>")
        }),
        ("CJK", |_| {
            "今日は新しいクライアントを試しました 🎉 とても速いです。".to_owned()
        }),
        ("emoji only", |_| "🎉 😄 👍🏽 ❤️".to_owned()),
    ];
    for (label, make) in variants {
        let mut cold = Vec::new();
        let mut warm = Vec::new();
        let mut whole = Vec::new();
        for index in 0..120 {
            let content = make(BASIC_CONTENTS[index % BASIC_CONTENTS.len()]);
            let nodes = parse_message(&content);
            let all = spans(&nodes, &ctx());
            let shapes = rich_text::flow_shapes(&all, rich_text::is_jumbo(&nodes));
            let mut cache = LayoutCache::default();
            let start = Instant::now();
            cache.layout(&shapes, 600.0, 22.0, 16.0, &mut measure_text);
            cold.push(start.elapsed());
            let start = Instant::now();
            cache.layout(&shapes, 420.0, 22.0, 16.0, &mut measure_text);
            warm.push(start.elapsed());
            let start = Instant::now();
            let paragraph =
                <iced::Renderer as iced::advanced::text::Renderer>::Paragraph::with_text(
                    iced::advanced::Text {
                        content: content.as_str(),
                        bounds: iced::Size::new(600.0, f32::INFINITY),
                        size: iced::Pixels(16.0),
                        line_height: iced::widget::text::LineHeight::Absolute(iced::Pixels(22.0)),
                        font: FONT_SANS,
                        align_x: iced::widget::text::Alignment::Default,
                        align_y: iced::alignment::Vertical::Top,
                        shaping: iced::widget::text::Shaping::Advanced,
                        wrapping: iced::widget::text::Wrapping::WordOrGlyph,
                    },
                );
            std::hint::black_box(paragraph.min_bounds());
            whole.push(start.elapsed());
        }
        let report = |name: &str, mut times: Vec<Duration>| {
            times.sort();
            let total: Duration = times.iter().sum();
            eprintln!(
                "{label:>10} {name:>18}: median {:>8.1?}  p99 {:>8.1?}  total {:>8.1?}",
                percentile(&times, 0.5),
                percentile(&times, 0.99),
                total
            );
        };
        report("flow cold", cold);
        report("flow new width", warm);
        report("iced paragraph", whole);
    }
}

/// `-webkit-line-clamp` (#666, the forum card's preview): text that fits stays as it is; a
/// longer one is cut to the lines with an ellipsis at the end.
#[test]
fn clamp_lines_cuts_with_an_ellipsis() {
    use flaxative_ui::theme::fonts::FONT_SANS_SEMIBOLD;
    use flaxative_ui::widgets::inline_flow::clamp_lines;

    let short = clamp_lines(
        &[("Ada: ", FONT_SANS_SEMIBOLD), ("hello", FONT_SANS)],
        14.0,
        20.0,
        300.0,
        2,
    );
    assert_eq!(short, "hello");
    let long = "word ".repeat(200);
    let cut = clamp_lines(
        &[("Ada: ", FONT_SANS_SEMIBOLD), (&long, FONT_SANS)],
        14.0,
        20.0,
        300.0,
        2,
    );
    assert!(cut.ends_with('\u{2026}'), "{cut}");
    assert!(cut.len() < long.len() / 2, "{}", cut.len());
    assert!(cut.len() > 40, "{cut}");
}

/// The text each line shows in display order (left to right), boxes as `[]`.
fn shown(shapes: &[Shape<'_>], flow: &FlowLayout) -> Vec<String> {
    let mut fragments: Vec<_> = flow.fragments.iter().collect();
    fragments.sort_by(|a, b| {
        (a.line, a.bounds.x)
            .partial_cmp(&(b.line, b.bounds.x))
            .expect("finite")
    });
    let mut out = vec![String::new(); flow.lines];
    for fragment in fragments {
        let line = &mut out[fragment.line];
        match (&fragment.kind, &shapes[fragment.run]) {
            (FragmentKind::Text, Shape::Text { text, .. }) => {
                line.push_str(&text[fragment.range.clone()]);
            }
            _ => line.push_str("[]"),
        }
    }
    out
}

/// Right-to-left words are put in display order on a left-to-right paragraph, as the
/// browser draws the original's messages (#295): an emoji between two Hebrew words goes with
/// them, a number keeps its place in the Hebrew run, left-to-right text after it stays
/// after it, and the line's pieces stand side by side from its start.
#[test]
fn right_to_left_words_in_display_order() {
    let shapes = [text("שלום "), emoji_box(), text(" עולם")];
    let flow = run(&shapes, 1000.0);
    assert_eq!(shown(&shapes, &flow), ["עולם [] שלום"]);
    // Side by side from x = 0, no gap and no overlap.
    let mut spans: Vec<(f32, f32)> = flow
        .fragments
        .iter()
        .map(|fragment| (fragment.bounds.x, fragment.bounds.x + fragment.bounds.width))
        .collect();
    spans.sort_by(|a, b| a.partial_cmp(b).expect("finite"));
    assert!(spans[0].0.abs() < 0.01);
    for pair in spans.windows(2) {
        assert!((pair[0].1 - pair[1].0).abs() < 0.01, "{spans:?}");
    }

    let shapes = [text("שלום עולם "), emoji_box(), text(" abc")];
    let flow = run(&shapes, 1000.0);
    assert_eq!(shown(&shapes, &flow), ["עולם שלום [] abc"]);

    let shapes = [text("abc שלום 123 עולם def")];
    let flow = run(&shapes, 1000.0);
    assert_eq!(shown(&shapes, &flow), ["abc עולם 123 שלום def"]);

    // Each line is ordered on its own: the Hebrew run wraps in its reading order.
    let shapes = [text("אחת שתיים שלוש ארבע")];
    let flow = run(&shapes, 90.0);
    assert_eq!(shown(&shapes, &flow), ["שתיים אחת ", "ארבע שלוש"]);

    // Left-to-right text alone is laid out as before (words of a run on one fragment).
    let shapes = [text("ab cd "), emoji_box()];
    let flow = run(&shapes, 1000.0);
    assert_eq!(flow.fragments.len(), 2);
}

/// A paragraph with right-to-left text and an emoji is drawn by the flow, its emoji as
/// images (#295).
#[test]
fn right_to_left_paragraph_with_emoji_uses_the_flow() {
    let spans = spans(&parse_message("שלום 😄 עולם"), &ctx());
    assert!(spans.iter().any(|span| span.emoji.is_some()));
    assert!(rich_text::uses_flow(&spans));
}
