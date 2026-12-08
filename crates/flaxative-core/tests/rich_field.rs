//! The rich text field (Bio editor plan, Task 1; spec §3.3, §5.2, §5.3, §8.1): filling from
//! wire text, spans that follow any edit, and the untrimmed conversion back.

use flaxative_core::chat::content::{ConvertRules, convert, convert_raw};
use flaxative_core::chat::rich_field::{Names, RichField, hydrate};
use flaxative_core::chat::{EmojiRef, MentionKind, MentionSpan};
use fluxer_proto::Snowflake;
use fluxer_proto::models::GuildEmoji;
use proptest::prelude::*;

const ADA: u64 = 1;
const GENERAL: u64 = 2;
const WAVE: u64 = 3;
const UNNAMED: u64 = 5;
const PARTY: u64 = 6;
/// An emoji renamed since the bio was written: the wire says `old`.
const RENAMED: u64 = 7;

fn user(id: Snowflake) -> Option<String> {
    match id.0 {
        ADA => Some("ada".to_owned()),
        8 => Some("bé".to_owned()),
        _ => None,
    }
}

/// `UNNAMED` is known but has no name (a DM), so it is not shown by name.
fn channel(id: Snowflake) -> Option<String> {
    match id.0 {
        GENERAL => Some("general".to_owned()),
        UNNAMED => None,
        _ => None,
    }
}

fn emoji(id: Snowflake) -> Option<(String, bool)> {
    match id.0 {
        WAVE => Some(("wave".to_owned(), false)),
        PARTY => Some(("party".to_owned(), true)),
        RENAMED => Some(("new".to_owned(), false)),
        _ => None,
    }
}

fn names() -> Names<'static> {
    Names {
        user: &user,
        channel: &channel,
        emoji: &emoji,
    }
}

fn rules() -> ConvertRules {
    ConvertRules {
        custom_emoji: vec![GuildEmoji {
            id: Snowflake(WAVE),
            name: "wave".to_owned(),
            animated: false,
        }],
        convert_emoticons: false,
    }
}

fn custom(id: u64, name: &str, animated: bool) -> MentionKind {
    MentionKind::Emoji(EmojiRef::Custom {
        id: Snowflake(id),
        name: name.to_owned(),
        animated,
    })
}

/// The text each span covers, with its kind.
fn covered(field: &RichField) -> Vec<(&str, MentionKind)> {
    field
        .mentions
        .iter()
        .map(|span| (&field.text[span.start..span.end], span.kind.clone()))
        .collect()
}

#[test]
fn hydrate_table() {
    struct Case {
        name: &'static str,
        wire: &'static str,
        text: &'static str,
        spans: Vec<(&'static str, MentionKind)>,
    }
    let cases = [
        Case {
            name: "known user",
            wire: "hi <@1>!",
            text: "hi @ada!",
            spans: vec![("@ada", MentionKind::User(Snowflake(ADA)))],
        },
        Case {
            name: "unknown user",
            wire: "hi <@999>",
            text: "hi <@999>",
            spans: vec![],
        },
        Case {
            name: "known, named channel",
            wire: "see <#2>",
            text: "see #general",
            spans: vec![("#general", MentionKind::Channel(Snowflake(GENERAL)))],
        },
        Case {
            name: "known, unnamed channel",
            wire: "see <#5>",
            text: "see <#5>",
            spans: vec![],
        },
        Case {
            name: "custom emoji",
            wire: "<:wave:3>",
            text: ":wave:",
            spans: vec![(":wave:", custom(WAVE, "wave", false))],
        },
        Case {
            name: "animated custom emoji",
            wire: "<a:party:6>",
            text: ":party:",
            spans: vec![(":party:", custom(PARTY, "party", true))],
        },
        Case {
            name: "renamed emoji shows its current name, keeps its wire form",
            wire: "<:old:7>",
            text: ":new:",
            spans: vec![(":new:", custom(RENAMED, "old", false))],
        },
        Case {
            name: "unknown emoji",
            wire: "<:gone:404>",
            text: "<:gone:404>",
            spans: vec![],
        },
        Case {
            name: "role mention stays literal",
            wire: "<@&4>",
            text: "<@&4>",
            spans: vec![],
        },
        Case {
            name: "two tokens in a row",
            wire: "<@1><:wave:3>",
            text: "@ada:wave:",
            spans: vec![
                ("@ada", MentionKind::User(Snowflake(ADA))),
                (":wave:", custom(WAVE, "wave", false)),
            ],
        },
        Case {
            name: "between multi-byte characters",
            wire: "é<@8>ü",
            text: "é@béü",
            spans: vec![("@bé", MentionKind::User(Snowflake(8)))],
        },
        Case {
            name: "inside inline code",
            wire: "`<@1>` <@1>",
            text: "`<@1>` @ada",
            spans: vec![("@ada", MentionKind::User(Snowflake(ADA)))],
        },
        Case {
            name: "inside a fence",
            wire: "```\n<:wave:3>\n```",
            text: "```\n<:wave:3>\n```",
            spans: vec![],
        },
        Case {
            name: "an id that overflows",
            wire: "<@99999999999999999999999>",
            text: "<@99999999999999999999999>",
            spans: vec![],
        },
        Case {
            name: "a nickname mention is not the original's pattern",
            wire: "<@!1>",
            text: "<@!1>",
            spans: vec![],
        },
        Case {
            name: "unclosed",
            wire: "<@1",
            text: "<@1",
            spans: vec![],
        },
        Case {
            name: "a token the display would swallow stays literal",
            wire: "<<@1>>",
            text: "<<@1>>",
            spans: vec![],
        },
    ];
    for case in cases {
        let field = hydrate(case.wire, &names());
        assert_eq!(field.text, case.text, "{}: text", case.name);
        assert_eq!(field.cursor, field.text.len(), "{}: cursor", case.name);
        assert_eq!(covered(&field), case.spans, "{}: spans", case.name);
        assert_eq!(
            field.wire(&rules()),
            case.wire,
            "{}: back to wire",
            case.name
        );
    }
}

/// Wire text from known tokens and text without `:` or a backtick.
fn wire_text() -> impl Strategy<Value = String> {
    let token = prop_oneof![
        Just("<@1>".to_owned()),
        Just("<@8>".to_owned()),
        Just("<#2>".to_owned()),
        Just("<:wave:3>".to_owned()),
        Just("<a:party:6>".to_owned()),
        Just("<:old:7>".to_owned()),
        "[^:`]{0,6}",
    ];
    prop::collection::vec(token, 0..10).prop_map(|parts| parts.concat())
}

proptest! {
    /// Review Focus 2: filling then converting back gives the wire text again.
    #[test]
    fn hydrate_then_wire_is_identity(wire in wire_text()) {
        let field = hydrate(&wire, &names());
        prop_assert_eq!(field.wire(&rules()), wire);
    }

    #[test]
    fn hydrate_never_panics(wire in any::<String>()) {
        let field = hydrate(&wire, &names());
        assert_well_formed(&field);
    }

    /// Review Focus 2: spans stay sorted, disjoint, inside the text, on boundaries, and over
    /// their names, whatever is edited.
    #[test]
    fn spans_survive_any_edit_sequence(
        wire in wire_text(),
        edits in prop::collection::vec(edit(), 0..12),
    ) {
        let mut field = hydrate(&wire, &names());
        for step in edits {
            apply(&mut field, step);
            assert_well_formed(&field);
        }
    }

    /// `convert` is `convert_raw` trimmed, whatever the text and spans.
    #[test]
    fn convert_is_convert_raw_trimmed(
        text in "[ \\na-z:`<>@#()]{0,24}",
        start in 0usize..24,
        len in 0usize..8,
        emoticons in any::<bool>(),
    ) {
        let spans = [MentionSpan {
            start,
            end: start + len,
            kind: MentionKind::User(Snowflake(ADA)),
        }];
        let rules = ConvertRules { convert_emoticons: emoticons, ..rules() };
        let raw = convert_raw(&text, &spans, &rules);
        prop_assert_eq!(convert(&text, &spans, &rules), raw.trim());
    }
}

#[derive(Clone, Debug)]
enum Edit {
    /// `edited` with `insert` replacing the range at these fractions of the text.
    Typed { from: u8, to: u8, insert: String },
    /// `insert` of a picked emoji at these fractions.
    Picked { from: u8, to: u8 },
}

fn edit() -> impl Strategy<Value = Edit> {
    prop_oneof![
        (any::<u8>(), any::<u8>(), "[a-zé@#:<> ]{0,4}")
            .prop_map(|(from, to, insert)| Edit::Typed { from, to, insert }),
        (any::<u8>(), any::<u8>()).prop_map(|(from, to)| Edit::Picked { from, to }),
    ]
}

/// A byte offset of `text` at fraction `at / 255`, any byte (boundaries are the field's job).
fn offset(text: &str, at: u8) -> usize {
    text.len() * usize::from(at) / 255
}

fn floor_boundary(text: &str, mut at: usize) -> usize {
    while !text.is_char_boundary(at) {
        at -= 1;
    }
    at
}

fn apply(field: &mut RichField, step: Edit) {
    match step {
        Edit::Typed { from, to, insert } => {
            let (a, b) = (offset(&field.text, from), offset(&field.text, to));
            let (a, b) = (
                floor_boundary(&field.text, a.min(b)),
                floor_boundary(&field.text, a.max(b)),
            );
            let text = format!("{}{insert}{}", &field.text[..a], &field.text[b..]);
            let cursor = a + insert.len();
            field.edited(&text, cursor);
        }
        Edit::Picked { from, to } => {
            let (a, b) = (offset(&field.text, from), offset(&field.text, to));
            field.insert(
                a.min(b)..a.max(b),
                ":wave:",
                Some(custom(WAVE, "wave", false)),
            );
        }
    }
}

fn assert_well_formed(field: &RichField) {
    assert!(field.cursor <= field.text.len());
    assert!(field.text.is_char_boundary(field.cursor));
    let mut end = 0;
    for span in &field.mentions {
        assert!(span.start >= end, "spans sorted and disjoint");
        assert!(span.start < span.end && span.end <= field.text.len());
        assert!(field.text.is_char_boundary(span.start));
        assert!(field.text.is_char_boundary(span.end));
        let shown = &field.text[span.start..span.end];
        let fits = match &span.kind {
            MentionKind::User(_) => shown.starts_with('@'),
            MentionKind::Channel(_) => shown.starts_with('#'),
            MentionKind::Emoji(_) => {
                shown.len() >= 2 && shown.starts_with(':') && shown.ends_with(':')
            }
            other => panic!("unexpected span kind {other:?}"),
        };
        assert!(fits, "the span covers its name");
        end = span.end;
    }
    assert_eq!(
        field.spans(),
        field
            .mentions
            .iter()
            .map(|s| s.start..s.end)
            .collect::<Vec<_>>()
    );
}

#[test]
fn an_edit_inside_a_span_drops_it() {
    let mut field = hydrate("hi <:wave:3>", &names());
    assert_eq!(field.text, "hi :wave:");
    // Delete the "v".
    field.edited("hi :wae:", 6);
    assert_eq!(field.text, "hi :wae:");
    assert!(field.mentions.is_empty());
    assert_eq!(field.cursor, 6);
    assert!(!field.wire(&rules()).contains("<:wave:3>"));
    assert_eq!(field.wire(&rules()), "hi :wae:");
}

#[test]
fn edits_around_a_span_keep_it() {
    let mut field = hydrate("<:wave:3> there", &names());
    field.edited("hey :wave: there", 4);
    field.edited("hey :wave: there!", 17);
    assert_eq!(
        covered(&field),
        vec![(":wave:", custom(WAVE, "wave", false))]
    );
    assert_eq!(field.wire(&rules()), "hey <:wave:3> there!");
}

#[test]
fn insert_puts_the_cursor_after_it() {
    let mut field = hydrate("ab", &names());
    field.insert(1..1, ":wave:", Some(custom(WAVE, "wave", false)));
    assert_eq!(field.text, "a:wave:b");
    assert_eq!(field.cursor, 7);
    assert_eq!(field.spans(), vec![1..7]);
    assert_eq!(field.wire(&rules()), "a<:wave:3>b");
    // A range off a character boundary is clamped, never split.
    let mut field = hydrate("é", &names());
    field.insert(1..1, "x", None);
    assert_eq!(field.text, "xé");
    assert_eq!(field.cursor, 1);
}

#[test]
fn edited_clamps_the_cursor() {
    let mut field = RichField::default();
    field.edited("é", 1);
    assert_eq!(field.cursor, 0);
    field.edited("é", 99);
    assert_eq!(field.cursor, 2);
}

#[test]
fn convert_raw_keeps_white_space() {
    let rules = rules();
    assert_eq!(convert_raw("  hi \n", &[], &rules), "  hi \n");
    assert_eq!(convert("  hi \n", &[], &rules), "hi");
    let inputs = [
        "hello",
        "  :wave:  ",
        ":smile: and :wave:",
        "`:wave:` ```\n:wave:\n```",
        "https://example.com/:wave: :)",
        "\n\n<@1>\t",
        "",
    ];
    for emoticons in [false, true] {
        let rules = ConvertRules {
            convert_emoticons: emoticons,
            ..rules.clone()
        };
        for text in inputs {
            assert_eq!(
                convert(text, &[], &rules),
                convert_raw(text, &[], &rules).trim(),
                "{text:?}"
            );
        }
    }
}

#[test]
fn debug_hides_the_texts() {
    let field = hydrate("SECRET-BIO <@1> <:wave:3>", &names());
    let debug = format!("{field:?}");
    assert!(!debug.contains("SECRET"), "{debug}");
    assert!(!debug.contains("ada"), "{debug}");
    assert!(!debug.contains("wave"), "{debug}");
    assert_eq!(
        debug,
        format!("RichField({} bytes, 2 spans)", field.text.len())
    );
}

#[test]
fn a_pick_beside_the_same_emoji_keeps_both_spans() {
    let mut field = hydrate("<:wave:3>", &names());
    field.insert(0..0, ":wave:", Some(custom(WAVE, "wave", false)));
    assert_eq!(field.spans(), vec![0..6, 6..12]);
    let mut field = hydrate("<@1>", &names());
    field.insert(0..0, "@ada", Some(MentionKind::User(Snowflake(ADA))));
    assert_eq!(field.spans(), vec![0..4, 4..8]);
    assert_eq!(field.wire(&rules()), "<@1><@1>");
}
