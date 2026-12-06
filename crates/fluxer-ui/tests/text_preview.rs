//! The inline preview of text and code attachments (#377): the lines it shows collapsed and
//! expanded, the expand button's label, and the preview in a message's attachments.

use fluxer_ui::widgets::message_content::text_preview::{
    MAX_EXPANDED_LINES, expand_label, line_count, shown_text,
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
