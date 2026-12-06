//! Long unbroken text (#662): a token wider than its line (a URL, a hash) breaks where it
//! overflows instead of running out of its container, as the original's
//! `overflow-wrap: break-word` / `word-break: break-word` (`Markup.module.css` `.markup`,
//! `Message.module.css`, `ChannelEmbed.module.css` `.embedFieldValue`) and `pre-wrap` code.
//!
//! Each surface is laid out and drawn in a narrow column at the left of the frame with the
//! software renderer; nothing may be drawn right of the column.

use std::collections::BTreeSet;

use flaxative_ui::widgets::message_content::embed::{self, Display, ViewCtx};
use flaxative_ui::widgets::rich_text::{self, RenderCtx, parse_message};
use fluxer_markdown_parser::Node;
use fluxer_proto::Snowflake;
use fluxer_proto::models::Embed;
use iced::widget::container;
use iced::{Element, Point};
use serde_json::{Value, json};
use time::UtcOffset;

mod headless;
use headless::{Harness, SIZE, pixel};

/// The column the surfaces are drawn in, from the frame's left edge.
const COLUMN: f32 = 280.0;

/// The URL of the report: 76 characters with no break opportunity after `channels/`.
const LONG_URL: &str = "https://fluxer.forked.io/channels/1554245914976059392/1571586700650479616";

/// A token with no break opportunity at all, wider than the column at any text size.
const LONG_TOKEN: &str = "0123456789abcdef0123456789abcdef0123456789abcdef0123456789abcdef";

/// The darkest level that counts as drawn.
const FAINT: u8 = 8;

const NOON: i64 = 1_794_484_800;

/// The x of the right-most pixel drawn at or right of the column's edge, if any. A pixel
/// within [`FAINT`] of the black clear colour is not drawn: the anti-aliasing of a rounded
/// border's corner may bleed a level or two past its box.
fn drawn_past_column<Message>(
    element: Element<'_, Message, flaxative_ui::theme::Theme>,
) -> Option<usize> {
    let mut harness = Harness::new();
    let column = container(element).width(COLUMN);
    let frame = harness.frame(column);
    let pixels = harness.draw(&frame, Point::new(-10.0, -10.0), "text_wrap");
    #[expect(
        clippy::cast_possible_truncation,
        clippy::cast_sign_loss,
        reason = "the frame size is a small positive integer"
    )]
    let (width, height) = (SIZE.width as usize, SIZE.height as usize);
    #[expect(
        clippy::cast_possible_truncation,
        clippy::cast_sign_loss,
        reason = "a small positive width"
    )]
    let edge = COLUMN as usize;
    (edge..width)
        .rev()
        .find(|&x| (0..height).any(|y| pixel(&pixels, x, y)[..3].iter().any(|&c| c > FAINT)))
}

/// `what`'s overflow, if it draws past the column.
fn overflow<Message>(
    what: &str,
    element: Element<'_, Message, flaxative_ui::theme::Theme>,
) -> Option<String> {
    drawn_past_column(element)
        .map(|x| format!("{what}: drawn up to x = {x}, past the {COLUMN} px column"))
}

/// Fails with every overflow of `checks`.
fn assert_none(checks: impl IntoIterator<Item = Option<String>>) {
    let overflows: Vec<String> = checks.into_iter().flatten().collect();
    assert!(overflows.is_empty(), "{overflows:#?}");
}

fn embed(value: Value) -> Embed {
    serde_json::from_value(value).expect("an embed")
}

fn display() -> Display {
    Display {
        render_embeds: true,
        inline_media: true,
        suppress: false,
        now_unix: NOON,
        utc_offset: UtcOffset::UTC,
        time: Default::default(),
    }
}

/// Draws the embed through `embed::view`: its overflow, if it draws past the column.
fn embed_overflow(what: &str, value: Value) -> Option<String> {
    let revealed = BTreeSet::new();
    let name = |_: Snowflake| "x".to_owned();
    let none = |_: Snowflake| None;
    let render = RenderCtx {
        resolve_user: &name,
        resolve_channel: &name,
        resolve_role: &name,
        resolve_role_color: &none,
        revealed_spoilers: &revealed,
        utc_offset: UtcOffset::UTC,
        now_unix: NOON,
        emoji: None,
        animate_emoji: false,
        display: Default::default(),
    };
    let ctx = ViewCtx {
        images: None,
        elapsed: std::time::Duration::ZERO,
        autoplay: true,
        render,
        suppress: false,
        videos: None,
        spoilers: Default::default(),
    };
    let embeds = [embed(value)];
    let models = embed::models(&embeds, &display());
    assert_eq!(models.len(), 1, "{what}: one card");
    overflow(what, embed::view(&models[0], &ctx))
}

fn render_ctx<'a>(
    revealed: &'a BTreeSet<usize>,
    name: &'a dyn Fn(Snowflake) -> String,
    none: &'a dyn Fn(Snowflake) -> Option<iced::Color>,
) -> RenderCtx<'a> {
    RenderCtx {
        resolve_user: name,
        resolve_channel: name,
        resolve_role: name,
        resolve_role_color: none,
        revealed_spoilers: revealed,
        utc_offset: UtcOffset::UTC,
        now_unix: NOON,
        emoji: None,
        animate_emoji: false,
        display: Default::default(),
    }
}

/// Draws `content` as message text: its overflow, if it draws past the column.
fn message_overflow(what: &str, content: &str) -> Option<String> {
    let revealed = BTreeSet::new();
    let name = |_: Snowflake| "x".to_owned();
    let none = |_: Snowflake| None;
    let ctx = render_ctx(&revealed, &name, &none);
    let nodes: Vec<Node> = parse_message(content);
    overflow(what, rich_text::rich_text(&nodes, &ctx))
}

/// The report: a link preview (plain-text description) whose description has the URL.
#[test]
fn link_embed_description_breaks_a_long_url() {
    assert_none([embed_overflow(
        "link embed description",
        json!({
            "type": "link",
            "url": "https://git.forked.io/charles/fluxer-native/issues/661",
            "provider": {"name": "Forgejo: Beyond coding. We forge."},
            "title": "After pasting an image, focus is not in the composer",
            "description": format!(
                "**Reported by** wickedsun in #flaxative-bug-reports ({LONG_URL}), \
                 2026-11-15 18:04Z (second report in the same post)."
            ),
        }),
    )]);
}

/// A token with no break opportunity at all in every text part of a link card.
#[test]
fn link_embed_parts_break_a_long_token() {
    let url = "https://example.org/";
    assert_none([
        embed_overflow(
            "link embed title",
            json!({"type": "link", "url": url, "title": LONG_TOKEN}),
        ),
        embed_overflow(
            "link embed provider",
            json!({"type": "link", "url": url, "provider": {"name": LONG_TOKEN}, "title": "t"}),
        ),
        embed_overflow(
            "link embed description",
            json!({"type": "link", "url": url, "description": LONG_TOKEN}),
        ),
    ]);
}

/// A bot's embed (Markdown): the title, description, fields, footer and author.
#[test]
fn rich_embed_parts_break_a_long_token() {
    assert_none([
        embed_overflow(
            "rich embed description",
            json!({"type": "rich", "description": format!("see {LONG_URL} and {LONG_TOKEN}")}),
        ),
        embed_overflow(
            "rich embed title",
            json!({"type": "rich", "title": LONG_TOKEN}),
        ),
        embed_overflow(
            "rich embed fields",
            json!({"type": "rich", "fields": [
                {"name": LONG_TOKEN, "value": LONG_TOKEN, "inline": false},
                {"name": "a", "value": LONG_URL, "inline": true},
                {"name": "b", "value": LONG_TOKEN, "inline": true},
            ]}),
        ),
        embed_overflow(
            "rich embed footer",
            json!({"type": "rich", "description": "d", "footer": {"text": LONG_TOKEN}}),
        ),
        embed_overflow(
            "rich embed author",
            json!({"type": "rich", "description": "d", "author": {"name": LONG_TOKEN}}),
        ),
    ]);
}

/// Message text: plain, a link, inline code and code blocks.
#[test]
fn message_text_breaks_a_long_token() {
    assert_none([
        message_overflow("plain text", &format!("look: {LONG_TOKEN} here")),
        message_overflow("a link", &format!("see {LONG_URL} for the report")),
        message_overflow("inline code", &format!("run `{LONG_TOKEN}` first")),
        message_overflow("a code block", &format!("```\n{LONG_TOKEN}\n```")),
        message_overflow(
            "a highlighted code block",
            &format!("```rust\nlet x = \"{LONG_TOKEN}\";\n```"),
        ),
    ]);
}
