//! The message view without a window (Foundation plan, Task 20): the layout engine of the
//! virtualised list (`message_list::layout` and the anchor and reach-top rules around it),
//! the typing line of the composer, and the models the message rows are drawn from. The
//! store is driven through `App::apply` with the scrubbed fixtures in `fixtures/`.
//!
//! Nothing here builds a renderer, so this binary runs on every CI runner. The tests that
//! run the real widgets are in `message_view.rs`.

use flaxative_core::{CoreEvent, MessageState, UserAction};
use flaxative_ui::screens::main::composer::{self, status_rail::typing_summary};
use flaxative_ui::screens::main::messages;
use flaxative_ui::widgets::composer as text_area;
use flaxative_ui::widgets::message_list::{
    Anchor, REACH_TOP_DISTANCE, ReachTop, Row, VisibleRange, anchor_at, layout, max_scroll,
    reveal_offset, scroll_for_anchor,
};
use flaxative_ui::widgets::{day_separator, message_row};
use fluxer_proto::Snowflake;
use iced::widget::text_editor;
use time::macros::date;

mod common;
use common::{
    ADA, BOB, GENERAL, NEW, TYPING_START, app_with_history, app_with_history_in_zone, dispatch,
    message, user,
};

fn rows(ids: impl IntoIterator<Item = u64>, height: f32) -> Vec<Row> {
    ids.into_iter()
        .map(|id| Row {
            id: Some(Snowflake(id)),
            height,
        })
        .collect()
}

fn heights(rows: &[Row]) -> Vec<f32> {
    rows.iter().map(|row| row.height).collect()
}

/// Where the top of row `id` is, measured from the top of the viewport.
fn top_in_viewport(rows: &[Row], id: u64, scroll: f32) -> f32 {
    let index = rows
        .iter()
        .position(|row| row.id == Some(Snowflake(id)))
        .expect("row");
    rows[..index].iter().map(|row| row.height).sum::<f32>() - scroll
}

#[test]
fn only_visible_rows_are_laid_out() {
    let all = heights(&rows(0..1000, 40.0));

    // Ten rows fill the viewport exactly.
    assert_eq!(
        layout(&all, 400.0, 4000.0),
        VisibleRange {
            start: 100,
            end: 110,
            first_top: 0.0
        }
    );
    // Scrolled into a row: it is still there, cut off at the top, and one more shows below.
    assert_eq!(
        layout(&all, 400.0, 4010.0),
        VisibleRange {
            start: 100,
            end: 111,
            first_top: -10.0
        }
    );
    // The end of the list, and a scroll offset beyond it.
    let bottom = VisibleRange {
        start: 990,
        end: 1000,
        first_top: 0.0,
    };
    assert_eq!(layout(&all, 400.0, max_scroll(&all, 400.0)), bottom);
    assert_eq!(layout(&all, 400.0, 1.0e9), bottom);
    assert_eq!(layout(&all, 400.0, -50.0).start, 0);
    assert_eq!(layout(&all, 400.0, f32::NAN).start, 0);

    // Rows of different heights.
    let mixed = [20.0, 100.0, 30.0, 500.0, 40.0];
    assert_eq!(
        layout(&mixed, 100.0, 130.0),
        VisibleRange {
            start: 2,
            end: 4,
            first_top: -10.0
        }
    );

    // A channel with less than a screen of messages: they sit at the bottom, like a chat.
    assert_eq!(
        layout(&[40.0, 40.0, 40.0], 400.0, 0.0),
        VisibleRange {
            start: 0,
            end: 3,
            first_top: 280.0
        }
    );
    assert_eq!(max_scroll(&[40.0, 40.0, 40.0], 400.0), 0.0);

    // Nothing to show.
    let empty = layout(&[], 400.0, 0.0);
    assert_eq!((empty.start, empty.end), (0, 0));
    let no_viewport = layout(&all, 0.0, 4000.0);
    assert_eq!(no_viewport.start, no_viewport.end);
}

#[test]
fn prepend_keeps_anchor_row_in_place() {
    // Messages 100..150, each 40 px, behind a day separator of 20 px.
    let mut before = vec![Row {
        id: None,
        height: 20.0,
    }];
    before.extend(rows(100..150, 40.0));
    let scroll = 510.0;

    // The anchor is the first message that shows: 112 starts at 500 and ends at 540.
    let anchor = anchor_at(&before, scroll).expect("an anchor");
    assert_eq!(
        anchor,
        Anchor {
            id: Snowflake(112),
            offset: -10.0
        }
    );
    assert_eq!(scroll_for_anchor(&before, anchor), Some(scroll));

    // An older page arrives: 50 rows of another height, and the separator moves above them.
    let mut after = vec![Row {
        id: None,
        height: 20.0,
    }];
    after.extend(rows(50..100, 64.0));
    after.extend(rows(100..150, 40.0));
    let scroll_after = scroll_for_anchor(&after, anchor).expect("the anchor row is still there");

    assert_eq!(scroll_after, scroll + 50.0 * 64.0);
    assert_eq!(
        top_in_viewport(&after, 112, scroll_after),
        top_in_viewport(&before, 112, scroll)
    );

    // A row above the anchor changes height (it was measured for real): same rule.
    after[3].height = 200.0;
    let scroll_resized = scroll_for_anchor(&after, anchor).expect("anchor");
    assert_eq!(top_in_viewport(&after, 112, scroll_resized), -10.0);

    // A separator is never the anchor (prepending moves it); the message after it is.
    assert_eq!(
        anchor_at(&before, 5.0),
        Some(Anchor {
            id: Snowflake(100),
            offset: 15.0
        })
    );
    // The anchor's message is gone (deleted): the caller keeps its offset.
    assert_eq!(scroll_for_anchor(&rows(0..10, 40.0), anchor), None);
    assert_eq!(anchor_at(&[], 0.0), None);
}

/// Where a message jumped to goes (#848), as the original's `layoutGetNodeAlignedScrollTop`
/// with `'center'`: centred, 8 px lower, never closer than 16 px to the top.
#[test]
fn reveal_offset_centres_the_row_jumped_to() {
    assert!((reveal_offset(40.0, 600.0) - 288.0).abs() < 0.01);
    assert!(
        (reveal_offset(600.0, 600.0) - 16.0).abs() < 0.01,
        "a row as high as the list"
    );
    assert!(
        (reveal_offset(2000.0, 600.0) - 16.0).abs() < 0.01,
        "a row higher than it"
    );
    assert!(
        (reveal_offset(f32::NAN, 600.0) - 308.0).abs() < 0.01,
        "no height yet"
    );
}

#[test]
fn reach_top_fires_once_per_page() {
    let page_one = Some(Snowflake(100));
    let page_two = Some(Snowflake(50));
    let mut reach_top = ReachTop::default();

    assert!(!reach_top.check(page_one, 2000.0), "far from the top");
    assert!(!reach_top.check(page_one, REACH_TOP_DISTANCE + 1.0));
    assert!(reach_top.check(page_one, REACH_TOP_DISTANCE - 1.0));
    assert!(
        !reach_top.check(page_one, 300.0),
        "already asked for this page"
    );
    assert!(!reach_top.check(page_one, 0.0));

    // The page arrived (the oldest row is another one) and the top is still close.
    assert!(reach_top.check(page_two, 400.0));
    assert!(!reach_top.check(page_two, 10.0));

    // Scrolling away and back asks again: the request may have failed.
    assert!(!reach_top.check(page_two, 5000.0));
    assert!(reach_top.check(page_two, 100.0));

    // An empty list has no page to ask for.
    assert!(!ReachTop::default().check(None, 0.0));
}

#[test]
fn typing_summary_strings() {
    let names = |names: &[&str]| -> Vec<String> { names.iter().map(|&n| n.to_owned()).collect() };

    assert_eq!(typing_summary(&[]), None);
    assert_eq!(
        typing_summary(&names(&["Ada"])).as_deref(),
        Some("Ada is typing...")
    );
    assert_eq!(
        typing_summary(&names(&["Ada", "Bob"])).as_deref(),
        Some("Ada and Bob are typing...")
    );
    // The web app names up to three people (`TYPING_ROLLING_MAX_NAMES`).
    assert_eq!(
        typing_summary(&names(&["Ada", "Bob", "Cy"])).as_deref(),
        Some("Ada, Bob and Cy are typing...")
    );
    assert_eq!(
        typing_summary(&names(&["Ada", "Bob", "Cy", "Di"])).as_deref(),
        Some("Several people are typing...")
    );
    assert_eq!(
        typing_summary(&names(&["A", "B", "C", "D", "E", "F", "G"])).as_deref(),
        Some("Several people are typing...")
    );
}

// --- the models the views draw ---------------------------------------------------------

#[test]
fn rows_show_author_time_grouping_and_edits() {
    let mut edited = message(NEW + 2, BOB, "2026-11-10T09:05:00Z", "fixed");
    edited.edited_timestamp = Some(edited.timestamp);
    let app = app_with_history(vec![
        message(NEW, ADA, "2026-11-10T09:01:00Z", "hello"),
        message(NEW + 1, ADA, "2026-11-10T09:02:30Z", "again"),
        edited,
    ]);
    let state = messages::State::default();
    let model = messages::model(&app, &state);

    assert_eq!(model.channel, Some(GENERAL));
    assert_eq!(model.placeholder, "Message #general");
    let rows: Vec<_> = model
        .rows
        .iter()
        .map(|row| {
            (
                row.author.as_str(),
                row.time.as_str(),
                row.grouped,
                row.edited,
            )
        })
        .collect();
    assert_eq!(
        rows,
        [
            // `display_name`: ada's nickname in the fixture guild, or her user name.
            (model.rows[0].author.as_str(), "9:01 AM", false, false),
            (model.rows[0].author.as_str(), "9:02 AM", true, false),
            (model.rows[2].author.as_str(), "9:05 AM", false, true),
        ]
    );
    assert!(!model.rows[0].author.is_empty());
    assert_ne!(model.rows[0].author, model.rows[2].author);
    assert_eq!(model.rows[0].full_date, "10 November 2026 9:01 AM");
    assert!(model.rows.iter().all(|row| row.state == MessageState::Sent));
}

#[test]
fn row_times_follow_the_system_time_zone() {
    // Two hours east of UTC, as the startup load reads it from the system (#1001). The
    // view's state is the default one: the offset comes from the store, not from a field
    // the shell would have to remember to set.
    let mut app =
        app_with_history_in_zone(120, vec![message(NEW, ADA, "2026-11-10T23:30:00Z", "late")]);
    let state = messages::State::default();
    let model = messages::model(&app, &state);
    assert_eq!(model.rows[0].time, "1:30 AM");
    assert_eq!(model.rows[0].full_date, "11 November 2026 1:30 AM");

    // The system zone changes while the app runs (daylight saving time ends, or the user
    // picks another zone): the runtime reports it and the same message moves with it.
    app.apply(CoreEvent::SystemUtcOffset { minutes: -300 });
    let model = messages::model(&app, &state);
    assert_eq!(model.rows[0].time, "6:30 PM");
    assert_eq!(model.rows[0].full_date, "10 November 2026 6:30 PM");
}

#[test]
fn failed_message_offers_retry_with_its_nonce() {
    let mut app = app_with_history(vec![message(NEW, ADA, "2026-11-10T09:01:00Z", "hello")]);
    let mut state = messages::State::default();
    state.sync(&app);

    // Typing goes to the store as the draft; Enter sends it, and the store empties it.
    let typed = messages::update(
        &mut state,
        messages::Message::Composer(composer::Message::TextArea(text_area::Message::Edit(
            text_editor::Action::Edit(text_editor::Edit::Paste(std::sync::Arc::new(
                "on my way".to_owned(),
            ))),
        ))),
        &app,
    );
    assert!(
        matches!(
            typed.as_slice(),
            [UserAction::ComposerEdited { channel_id: GENERAL, text, .. }] if text == "on my way"
        ),
        "{typed:?}"
    );
    for action in typed {
        user(&mut app, action);
    }
    let sent = messages::update(
        &mut state,
        messages::Message::Composer(composer::Message::TextArea(text_area::Message::Key(
            text_area::Key::Send,
        ))),
        &app,
    );
    assert!(
        matches!(sent.as_slice(), [UserAction::SendDraft(GENERAL)]),
        "{sent:?}"
    );
    let effects: Vec<_> = sent
        .into_iter()
        .flat_map(|action| app.apply(CoreEvent::User(action)))
        .collect();
    // The store emptied its draft: the editor follows with the snapshot.
    state.sync(&app);
    assert_eq!(state.draft_text(), "");

    let pending = messages::model(&app, &state);
    let row = pending.rows.last().expect("the pending message");
    assert_eq!(row.state, MessageState::Pending);
    assert_eq!(row.opacity(), 0.5);

    // The send fails: the row turns into "Failed to send — Retry".
    let send = effects
        .iter()
        .find_map(|effect| match effect {
            flaxative_core::Effect::Api { id, .. } => Some(*id),
            _ => None,
        })
        .expect("the send request");
    app.apply(CoreEvent::EffectFailed {
        id: send,
        error: flaxative_core::CoreError::Network("offline".to_owned()),
    });
    let failed = messages::model(&app, &state);
    let row = failed.rows.last().expect("the failed message");
    assert_eq!(row.state, MessageState::Failed);
    assert_eq!(row.opacity(), 1.0);
    assert_eq!(message_row::FAILED_TEXT, "Failed to send");
    assert_eq!(message_row::RETRY_TEXT, "Retry");

    let retry = messages::update(
        &mut state,
        messages::Message::Retry {
            nonce: row.nonce.clone(),
        },
        &app,
    );
    assert!(
        matches!(retry.as_slice(), [UserAction::RetrySend { nonce }] if *nonce == row.nonce),
        "{retry:?}"
    );
    let resent = app.apply(CoreEvent::User(retry[0].clone()));
    assert!(
        resent
            .iter()
            .any(|effect| matches!(effect, flaxative_core::Effect::Api { .. })),
        "the nonce is the one the store knows: {resent:?}"
    );
}

#[test]
fn empty_draft_is_not_sent_and_scrolling_up_asks_for_history() {
    let app = app_with_history(vec![message(NEW, ADA, "2026-11-10T09:01:00Z", "hello")]);
    let mut state = messages::State::default();
    state.sync(&app);

    let nothing = messages::update(
        &mut state,
        messages::Message::Composer(composer::Message::TextArea(text_area::Message::Key(
            text_area::Key::Send,
        ))),
        &app,
    );
    assert!(nothing.is_empty(), "{nothing:?}");
    let older = messages::update(&mut state, messages::Message::ReachedTop, &app);
    assert!(
        matches!(older.as_slice(), [UserAction::ScrolledToOldest(GENERAL)]),
        "{older:?}"
    );
    let opened = messages::update(
        &mut state,
        messages::Message::RichText {
            message: Snowflake(NEW),
            event: flaxative_ui::widgets::rich_text::Message::LinkClicked(
                "https://example.com/a".to_owned(),
            ),
        },
        &app,
    );
    assert!(
        matches!(opened.as_slice(), [UserAction::OpenExternal { url }] if url == "https://example.com/a"),
        "{opened:?}"
    );
    // A link that is not a URL is ignored, not a panic.
    let ignored = messages::update(
        &mut state,
        messages::Message::RichText {
            message: Snowflake(NEW),
            event: flaxative_ui::widgets::rich_text::Message::LinkClicked("not a url".to_owned()),
        },
        &app,
    );
    assert!(ignored.is_empty(), "{ignored:?}");
}

#[test]
fn typing_line_names_who_is_typing() {
    let mut app = app_with_history(vec![message(NEW, ADA, "2026-11-10T09:01:00Z", "hello")]);
    let state = messages::State::default();
    assert_eq!(messages::model(&app, &state).typing, None);

    app.apply(CoreEvent::Gateway(dispatch(TYPING_START)));
    let typing = messages::model(&app, &state).typing.expect("a typing line");
    assert!(typing.ends_with(" is typing..."), "{typing}");
}

#[test]
fn day_separator_label_is_the_long_date() {
    assert_eq!(
        day_separator::label(date!(2026 - 11 - 10)),
        "10 November 2026"
    );
    assert_eq!(
        day_separator::label(date!(2026 - 01 - 01)),
        "1 January 2026"
    );
}

/// The `dailyuse` scenario's #general history (`fixtures/dailyuse/history.json`): mallory
/// (blocked) twice, linus, mallory once more.
const DAILYUSE_HISTORY: &str = include_str!("../../../fixtures/dailyuse/history.json");
const MALLORY_FIRST: Snowflake = Snowflake(1_554_264_344_517_148_672);
const MALLORY_SECOND: Snowflake = Snowflake(1_554_264_596_175_388_672);
const MALLORY_LAST: Snowflake = Snowflake(1_554_265_099_491_868_672);

/// The `dailyuse` READY with Forked's #general open and its history loaded.
fn dailyuse_general() -> flaxative_core::App {
    let mut app = common::dailyuse_app();
    common::user(&mut app, UserAction::SelectGuild(Some(common::GUILD)));
    common::user(&mut app, UserAction::SelectChannel(GENERAL));
    let history: serde_json::Value =
        serde_json::from_str(DAILYUSE_HISTORY).expect("the dailyuse history");
    let items: Vec<fluxer_proto::Message> =
        serde_json::from_value(history["messages"].clone()).expect("messages");
    app.apply(CoreEvent::Api(flaxative_core::ApiResult::Messages {
        channel_id: GENERAL,
        before: None,
        items: items.into_iter().rev().collect(),
    }));
    app
}

#[test]
fn blocked_group_row_reveals() {
    use flaxative_ui::widgets::message_list::blocked_group::{self, BlockedGroupView, Edge};

    let mut app = dailyuse_general();
    let mut state = messages::State::default();
    state.sync(&app);
    let shown = |app: &flaxative_core::App, state: &messages::State| -> Vec<Snowflake> {
        messages::model(app, state)
            .rows
            .iter()
            .map(|row| row.id)
            .collect()
    };

    // mallory's messages collapse into "2 blocked messages" and "1 blocked message"
    // (`BlockedMessageGroups.tsx:28-32`); none of them is a row.
    let model = messages::model(&app, &state);
    assert_eq!(
        model.blocked_groups,
        vec![
            BlockedGroupView {
                first_id: MALLORY_FIRST,
                label: "2 blocked messages".to_owned(),
                revealed: false,
            },
            BlockedGroupView {
                first_id: MALLORY_LAST,
                label: "1 blocked message".to_owned(),
                revealed: false,
            },
        ]
    );
    let rows = shown(&app, &state);
    assert!(
        !rows.contains(&MALLORY_FIRST) && !rows.contains(&MALLORY_LAST),
        "{rows:?}"
    );

    // A click reveals the group (`revealMessage(channelId, firstMessageId)`).
    let reveal = messages::update(
        &mut state,
        messages::Message::BlockedGroup {
            first_id: MALLORY_FIRST,
            revealed: false,
        },
        &app,
    );
    assert!(
        matches!(
            reveal.as_slice(),
            [UserAction::RevealBlockedGroup {
                channel_id: GENERAL,
                message_id,
            }] if *message_id == Some(MALLORY_FIRST)
        ),
        "{reveal:?}"
    );
    for action in reveal {
        common::user(&mut app, action);
    }
    let model = messages::model(&app, &state);
    assert!(model.blocked_groups[0].revealed);
    assert!(!model.blocked_groups[1].revealed);
    let rows = shown(&app, &state);
    assert!(
        rows.contains(&MALLORY_FIRST) && rows.contains(&MALLORY_SECOND),
        "{rows:?}"
    );
    assert!(!rows.contains(&MALLORY_LAST), "{rows:?}");
    // #601: the revealed messages sit on the group's shaded background, the content's
    // padding above the first and under the last; the collapsed group shades nothing.
    let shaded =
        blocked_group::revealed_rows(&flaxative_core::selectors::message_list(&app, GENERAL));
    assert_eq!(
        shaded.messages,
        std::collections::HashMap::from([
            (
                MALLORY_FIRST,
                Edge {
                    first: true,
                    last: false
                }
            ),
            (
                MALLORY_SECOND,
                Edge {
                    first: false,
                    last: true
                }
            ),
        ])
    );
    assert_eq!(shaded.divider, None);

    // Clicked again, it hides them (`onReveal(null)`).
    let hide = messages::update(
        &mut state,
        messages::Message::BlockedGroup {
            first_id: MALLORY_FIRST,
            revealed: true,
        },
        &app,
    );
    assert!(
        matches!(
            hide.as_slice(),
            [UserAction::RevealBlockedGroup {
                channel_id: GENERAL,
                message_id,
            }] if message_id.is_none()
        ),
        "{hide:?}"
    );
    for action in hide {
        common::user(&mut app, action);
    }
    assert!(!shown(&app, &state).contains(&MALLORY_FIRST));
    assert_eq!(
        blocked_group::revealed_rows(&flaxative_core::selectors::message_list(&app, GENERAL)),
        blocked_group::RevealedRows::default()
    );
}
