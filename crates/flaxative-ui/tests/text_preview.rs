//! The inline preview of text and code attachments (#377): the lines it shows collapsed and
//! expanded, the expand button's label, and the preview in a message's attachments.

mod common;
mod headless;

use flaxative_ui::widgets::message_content::text_preview::{
    MAX_EXPANDED_LINES, expand_label, expand_rows_label, line_count, shown_rows, shown_text,
};

#[test]
fn lines_and_labels() {
    assert_eq!(line_count(""), 0);
    assert_eq!(line_count("one"), 1);
    assert_eq!(line_count("a\r\nb\rc\nd"), 4);
    assert_eq!(line_count("a\n"), 2, "as `split(/\\r\\n|\\r|\\n/)`");
    assert_eq!(expand_label(24, false), "Expand (24 lines)");
    assert_eq!(expand_label(24, true), "Collapse (24 lines)");
    assert_eq!(expand_label(1, false), "Expand (1 line)");
}

#[test]
fn expanded_text_stops_at_a_hundred_lines() {
    let text: String = (1..=130).map(|n| format!("line {n}\n")).collect();
    let text = text.trim_end();
    let shown = shown_text(text, true);
    assert_eq!(line_count(&shown), MAX_EXPANDED_LINES + 1);
    assert!(shown.ends_with("... (30 lines left)"), "{shown}");
    let short = "a\nb";
    assert_eq!(shown_text(short, true), short);
    // Collapsed: the text as it is (the surface shows its first lines), at most 16 KiB.
    let long = "é".repeat(20_000);
    let collapsed = shown_text(&long, false);
    assert!(collapsed.len() <= 16 * 1024);
    assert!(long.starts_with(&collapsed));
}

/// A CSV file counts rows (`countKind: 'row'`), and stops at 100 of them expanded with a
/// "... (n rows left)" row (`inlineCsvRows`).
#[test]
fn csv_rows_and_labels() {
    assert_eq!(expand_rows_label(12, false), "Expand (12 rows)");
    assert_eq!(expand_rows_label(1, true), "Collapse (1 row)");
    let rows: Vec<Vec<String>> = (0..101).map(|n| vec![n.to_string()]).collect();
    let shown = shown_rows(&rows, true);
    assert_eq!(shown.len(), MAX_EXPANDED_LINES + 1);
    assert_eq!(
        shown[MAX_EXPANDED_LINES],
        vec!["... (1 row left)".to_owned()]
    );
    assert_eq!(shown_rows(&rows, false).len(), 101);
    assert_eq!(shown_rows(&rows[..3], true).len(), 3);
}

/// The copy button and "More options" of a preview: the copy goes to the store, the menu
/// is the main screen's.
#[test]
fn copy_and_menu_messages() {
    use flaxative_core::UserAction;
    use flaxative_ui::screens::main::messages::{self, Message, State};
    use flaxative_ui::widgets::message_content::attachments;
    use fluxer_proto::Snowflake;

    let app = common::app_with_history(Vec::new());
    let mut state = State::default();
    let attachment = Snowflake(5);
    let event = |event| Message::Attachment {
        message: Snowflake(42),
        event,
    };
    let actions = messages::update(
        &mut state,
        event(attachments::Message::CopyTextPreview(attachment)),
        &app,
    );
    assert!(matches!(actions.as_slice(), [UserAction::CopyTextPreview(id)] if *id == attachment));
    assert!(
        messages::update(
            &mut state,
            event(attachments::Message::TextPreviewMenu {
                attachment_id: attachment,
                position: iced::Point::ORIGIN,
            }),
            &app,
        )
        .is_empty()
    );
}

/// A CSV file draws as a table and a long text with "Wrap text" on draws too; "More
/// options" at the footer's right end reports where it is, for its menu to open under it,
/// and the menu opens right-aligned (#377).
#[test]
fn csv_table_and_more_options_draw() {
    use std::sync::Arc;

    use flaxative_core::chat::text_previews::TextPreview;
    use flaxative_ui::screens::main::menus;
    use flaxative_ui::widgets::message_content::attachments::Message;
    use flaxative_ui::widgets::message_content::text_preview::{Model, view};
    use fluxer_proto::Snowflake;
    use iced::{Point, mouse};

    let model = |name: &str, text: &str, csv: bool, wrap: bool| Model {
        attachment_id: Snowflake(5),
        filename: name.to_owned(),
        size: "1.2kB".to_owned(),
        text: Some(TextPreview::Loaded(Arc::from(text))),
        language: None,
        expanded: false,
        hidden: false,
        wrap,
        csv,
    };
    let csv: String = std::iter::once("name,score\n".to_owned())
        .chain((0..12).map(|n| format!("player {n},{}\n", n * 10)))
        .collect();
    let mut harness = headless::Harness::new();
    let mut frame = harness.frame(view(&model("scores.csv", &csv, true, false)));
    // The 6-row surface (25 px rows, 10 px padding, the 8 px scrollbar strip), the rule, then
    // the footer: "More options" is its last 32 px button, 10 px from the right.
    let clicked = harness.click(&mut frame, Point::new(524.0, 203.0), mouse::Button::Left);
    assert!(
        matches!(
            clicked.as_slice(),
            [Message::TextPreviewMenu { attachment_id, position }]
                if *attachment_id == Snowflake(5) && position.x > 530.0
        ),
        "{clicked:?}"
    );
    let long = "word ".repeat(400);
    let _ = harness.frame(view(&model("notes.txt", &long, false, true)));

    let app = common::app_with_history(Vec::new());
    let mut state = menus::State::default();
    let target = menus::Target::TextPreview {
        channel_id: common::GENERAL,
        message_id: Snowflake(42),
        attachment_id: Snowflake(5),
    };
    let _ = menus::update(
        &mut state,
        menus::Message::Open {
            target,
            position: Point::new(540.0, 220.0),
        },
        &app,
        false,
    );
    let open = state.open.expect("the menu");
    assert!(open.top_right);
}
