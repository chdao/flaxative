//! Selecting and copying message text (#946), as models: what is copied of each kind of
//! inline content (rule 6 of the spec), what clears the selection (rule 7), one selection in
//! the window (rule 4) and the message menu's "Copy" (rule 5). No renderer, so these run on
//! Windows too; `text_selection.rs` drives the widgets.

use std::collections::BTreeSet;

use flaxative_core::{CoreEvent, UserAction};
use flaxative_ui::Local;
use flaxative_ui::screens::main::message_actions::{self, menu};
use flaxative_ui::screens::main::{self, messages, threads};
use flaxative_ui::widgets::rich_text::{self, RenderCtx, parse_message};
use flaxative_ui::widgets::text_selection::{
    self, BlockKind, Clicks, Event, List, Marks, Root, TextPos, copied_text,
};
use fluxer_proto::Snowflake;
use iced::{Color, Point};
use serde_json::json;
use time::UtcOffset;

mod common;
use common::{
    ADA, CHARLIE, GENERAL, GUILD, app_with_history, dispatch, message, textchat_app, user,
};

/// "Release checklist", a thread of #general the user joined.
const THREAD: Snowflake = Snowflake(1_554_256_794_769_948_672);
const MINE: u64 = 1_554_260_000_000_000_101;
const ADAS: u64 = 1_554_260_000_000_000_102;
const OTHER: u64 = 1_554_260_000_000_000_103;

fn name(id: Snowflake) -> String {
    match id.0 {
        1 => "ada".to_owned(),
        2 => "general".to_owned(),
        _ => "role".to_owned(),
    }
}

fn no_color(_: Snowflake) -> Option<Color> {
    None
}

/// What a full selection of `content` copies.
fn copy_all(content: &str, revealed: &BTreeSet<usize>) -> String {
    let ctx = RenderCtx {
        resolve_user: &name,
        resolve_channel: &name,
        resolve_role: &name,
        resolve_role_color: &no_color,
        revealed_spoilers: revealed,
        utc_offset: UtcOffset::UTC,
        now_unix: 0,
        emoji: None,
        animate_emoji: false,
        display: Default::default(),
    };
    let blocks = rich_text::selectable_blocks(&parse_message(content), &ctx);
    let last = blocks.len() - 1;
    let marks = Marks {
        anchor: TextPos::new(0, 0),
        focus: TextPos::new(last, blocks[last].len()),
        dragging: false,
    };
    copied_text(&blocks, &marks)
        .map(text_selection::SelectedText::into_string)
        .unwrap_or_default()
}

#[test]
fn copied_text_is_what_is_displayed() {
    let none = BTreeSet::new();
    // Unicode emoji as the character, custom emoji as `:name:`.
    assert_eq!(
        copy_all("nice 🎉 and <:blob:1533494601170563073>!", &none),
        "nice 🎉 and :blob:!"
    );
    // Mentions as shown.
    assert_eq!(
        copy_all("hi <@1> see <#2> and <@&3>", &none),
        "hi @ada see #general and @role"
    );
    // Links as their shown text; a bare URL is shown, so it is the text.
    assert_eq!(
        copy_all(
            "read [the plan](https://example.com/plan) or https://example.com/raw",
            &none
        ),
        "read the plan or https://example.com/raw"
    );
    // Formatting is dropped, inline code keeps its text.
    assert_eq!(
        copy_all("**bold** *it* ~~gone~~ `x + 1`", &none),
        "bold it gone x + 1"
    );
    // One newline between blocks; a code block exactly, without the fence or its language.
    assert_eq!(
        copy_all(
            "before\n```rust\nfn main() {\n    println!(\"hi\");\n}\n```\nafter",
            &none
        ),
        "before\nfn main() {\n    println!(\"hi\");\n}\nafter"
    );
    // A quote's lines, without the quote marker.
    assert_eq!(copy_all("> quoted\nplain", &none), "quoted\nplain");
    // A spoiler that is not revealed is left out (`user-select: none`); revealed, it is in.
    assert_eq!(copy_all("a ||secret|| b", &none), "a  b");
    assert_eq!(
        copy_all("a ||secret|| b", &BTreeSet::from([0])),
        "a secret b"
    );
}

#[test]
fn blocks_are_paragraphs_and_code_blocks_in_document_order() {
    let none = BTreeSet::new();
    let ctx = RenderCtx {
        resolve_user: &name,
        resolve_channel: &name,
        resolve_role: &name,
        resolve_role_color: &no_color,
        revealed_spoilers: &none,
        utc_offset: UtcOffset::UTC,
        now_unix: 0,
        emoji: None,
        animate_emoji: false,
        display: Default::default(),
    };
    let blocks =
        rich_text::selectable_blocks(&parse_message("one\n> two\n```\nthree\n```\nfour"), &ctx);
    let kinds: Vec<(String, BlockKind)> = blocks
        .iter()
        .map(|block| (block.text.clone(), block.kind))
        .collect();
    assert_eq!(
        kinds,
        vec![
            ("one".to_owned(), BlockKind::Text),
            ("two".to_owned(), BlockKind::Text),
            ("three".to_owned(), BlockKind::Code),
            ("four".to_owned(), BlockKind::Text),
        ]
    );
}

/// #general with ada's message and one of the user's, then the thread open in the panel
/// with ada's message in it; the window's view state synced.
fn setup() -> (flaxative_core::App, Local) {
    let mut app = app_with_history(vec![
        message(
            ADAS,
            ADA,
            "2026-11-11T13:50:00Z",
            "select these words please",
        ),
        message(MINE, CHARLIE, "2026-11-11T13:51:00Z", "my own words"),
    ]);
    let mut local = Local::default();
    sync(&mut local, &app);
    let _ = &mut app;
    (app, local)
}

fn sync(local: &mut Local, app: &flaxative_core::App) {
    local.account.messages.sync(app);
    local.account.threads.sync(app, &local.account.messages);
}

fn select_event(id: u64, event: Event) -> messages::Message {
    messages::Message::RichText {
        message: Snowflake(id),
        event: rich_text::Message::Select(event),
    }
}

/// A drag over `from..to` of the first block of message `id`, in the channel's list.
fn drag(local: &mut Local, app: &flaxative_core::App, id: u64, from: usize, to: usize) {
    for event in [
        Event::Press {
            pos: TextPos::new(0, from),
            clicks: Clicks::Single,
        },
        Event::Drag(TextPos::new(0, to)),
    ] {
        main::update(local, main::Message::Messages(select_event(id, event)), app);
    }
    main::update(local, main::Message::TextSelection(Root::Released), app);
}

fn selected(local: &Local, app: &flaxative_core::App) -> Option<String> {
    main::selected_text(local, app).map(text_selection::SelectedText::into_string)
}

#[test]
fn a_drag_selects_and_a_double_or_triple_click_selects_a_word_or_the_block() {
    let (app, mut local) = setup();
    drag(&mut local, &app, ADAS, 7, 18);
    assert_eq!(selected(&local, &app).as_deref(), Some("these words"));
    let selection = local
        .account
        .messages
        .text_selection()
        .expect("a selection");
    assert_eq!(selection.list, List::Channel);
    assert!(!selection.dragging, "the release ended the drag");
    // Backwards works the same.
    drag(&mut local, &app, ADAS, 18, 7);
    assert_eq!(selected(&local, &app).as_deref(), Some("these words"));

    let double = Event::Press {
        pos: TextPos::new(0, 9),
        clicks: Clicks::Double,
    };
    main::update(
        &mut local,
        main::Message::Messages(select_event(ADAS, double)),
        &app,
    );
    assert_eq!(selected(&local, &app).as_deref(), Some("these"));
    let triple = Event::Press {
        pos: TextPos::new(0, 9),
        clicks: Clicks::Triple,
    };
    main::update(
        &mut local,
        main::Message::Messages(select_event(ADAS, triple)),
        &app,
    );
    assert_eq!(
        selected(&local, &app).as_deref(),
        Some("select these words please")
    );
    // A drag reported by another message does not move this one's selection.
    main::update(
        &mut local,
        main::Message::Messages(select_event(MINE, Event::Drag(TextPos::new(0, 2)))),
        &app,
    );
    assert_eq!(
        selected(&local, &app).as_deref(),
        Some("select these words please")
    );
}

#[test]
fn escape_and_a_press_elsewhere_clear_the_selection() {
    let (app, mut local) = setup();
    drag(&mut local, &app, ADAS, 0, 6);
    assert_eq!(selected(&local, &app).as_deref(), Some("select"));
    assert!(main::text_selection_active(&local));
    // Escape (the shell's ladder calls this).
    assert!(main::clear_text_selection(&mut local));
    assert_eq!(selected(&local, &app), None);
    assert!(!main::text_selection_active(&local));
    assert!(
        !main::clear_text_selection(&mut local),
        "nothing left to clear"
    );

    // A press anywhere that does not start a new selection.
    drag(&mut local, &app, ADAS, 0, 6);
    main::update(
        &mut local,
        main::Message::TextSelection(Root::Pressed),
        &app,
    );
    assert_eq!(selected(&local, &app), None);
}

#[test]
fn switching_channel_clears_the_selection() {
    let (mut app, mut local) = setup();
    drag(&mut local, &app, ADAS, 0, 6);
    user(&mut app, UserAction::SelectChannel(THREAD));
    sync(&mut local, &app);
    assert_eq!(local.account.messages.text_selection(), None);
}

#[test]
fn editing_or_deleting_the_message_clears_the_selection() {
    // Edited by its author.
    let (mut app, mut local) = setup();
    drag(&mut local, &app, ADAS, 0, 6);
    let update = json!({
        "op": 0,
        "t": "MESSAGE_UPDATE",
        "d": {
            "id": ADAS.to_string(),
            "channel_id": GENERAL.to_string(),
            "guild_id": GUILD.to_string(),
            "author": {"id": ADA.to_string(), "username": "ada", "discriminator": "0000"},
            "type": 0,
            "content": "select these other words",
            "timestamp": "2026-11-11T13:50:00Z",
            "edited_timestamp": "2026-11-11T13:55:00Z",
        }
    });
    app.apply(CoreEvent::Gateway(dispatch(&update.to_string())));
    sync(&mut local, &app);
    assert_eq!(local.account.messages.text_selection(), None, "edited");

    // An update that leaves the text alone (an embed unfurled) keeps it.
    drag(&mut local, &app, ADAS, 0, 6);
    app.apply(CoreEvent::Gateway(dispatch(&update.to_string())));
    sync(&mut local, &app);
    assert!(
        local.account.messages.text_selection().is_some(),
        "same text"
    );

    // Deleted.
    let delete = json!({
        "op": 0,
        "t": "MESSAGE_DELETE",
        "d": {
            "id": ADAS.to_string(),
            "channel_id": GENERAL.to_string(),
            "guild_id": GUILD.to_string(),
        }
    });
    app.apply(CoreEvent::Gateway(dispatch(&delete.to_string())));
    sync(&mut local, &app);
    assert_eq!(local.account.messages.text_selection(), None, "deleted");

    // Opened for editing inline.
    let (mut app, mut local) = setup();
    drag(&mut local, &app, MINE, 0, 2);
    assert_eq!(selected(&local, &app).as_deref(), Some("my"));
    user(
        &mut app,
        UserAction::StartEdit {
            channel_id: GENERAL,
            message_id: Snowflake(MINE),
        },
    );
    sync(&mut local, &app);
    assert_eq!(
        local.account.messages.text_selection(),
        None,
        "being edited"
    );
}

/// #general with ada's message and the thread open in the side panel with another of hers.
fn with_panel() -> (flaxative_core::App, Local) {
    let mut app = textchat_app(None);
    user(&mut app, UserAction::SelectGuild(Some(GUILD)));
    user(&mut app, UserAction::SelectChannel(GENERAL));
    app.apply(CoreEvent::Api(flaxative_core::ApiResult::Messages {
        channel_id: GENERAL,
        before: None,
        items: vec![message(
            ADAS,
            ADA,
            "2026-11-11T13:50:00Z",
            "select these words please",
        )],
    }));
    user(&mut app, UserAction::OpenThread(THREAD));
    let mut thread_message = message(OTHER, ADA, "2026-11-11T13:52:00Z", "in the thread");
    thread_message.channel_id = THREAD;
    app.apply(CoreEvent::Api(flaxative_core::ApiResult::Messages {
        channel_id: THREAD,
        before: None,
        items: vec![thread_message],
    }));
    assert_eq!(app.chat.threads.open_panel, Some(THREAD));
    let mut local = Local::default();
    sync(&mut local, &app);
    (app, local)
}

fn in_panel(message: messages::Message) -> main::Message {
    main::Message::Threads(threads::Message::Panel(threads::panel::Message::Chat(
        message,
    )))
}

#[test]
fn one_selection_in_the_window_and_closing_the_panel_clears_its_own() {
    let (mut app, mut local) = with_panel();
    drag(&mut local, &app, ADAS, 0, 6);
    assert_eq!(selected(&local, &app).as_deref(), Some("select"));

    // A selection in the panel replaces the channel's.
    for event in [
        Event::Press {
            pos: TextPos::new(0, 3),
            clicks: Clicks::Single,
        },
        Event::Drag(TextPos::new(0, 6)),
    ] {
        main::update(&mut local, in_panel(select_event(OTHER, event)), &app);
    }
    assert_eq!(local.account.messages.text_selection(), None);
    let panel = local
        .account
        .threads
        .panel
        .chat
        .text_selection()
        .expect("the panel's selection");
    assert_eq!(panel.list, List::ThreadPanel);
    assert_eq!(selected(&local, &app).as_deref(), Some("the"));

    // And back.
    drag(&mut local, &app, ADAS, 0, 6);
    assert_eq!(local.account.threads.panel.chat.text_selection(), None);
    assert_eq!(selected(&local, &app).as_deref(), Some("select"));

    // Closing the panel clears the panel's selection.
    main::update(
        &mut local,
        in_panel(select_event(
            OTHER,
            Event::Press {
                pos: TextPos::new(0, 0),
                clicks: Clicks::Double,
            },
        )),
        &app,
    );
    assert_eq!(selected(&local, &app).as_deref(), Some("in"));
    user(&mut app, UserAction::CloseThread);
    sync(&mut local, &app);
    assert_eq!(local.account.threads.panel.chat.text_selection(), None);
}

#[test]
fn the_menu_offers_copy_only_on_the_message_holding_the_selection() {
    let (app, mut local) = setup();
    drag(&mut local, &app, ADAS, 7, 12);
    let open = |message_id: u64| {
        main::Message::Messages(messages::Message::Actions(
            message_actions::Message::OpenMenu {
                channel_id: GENERAL,
                message_id: Snowflake(message_id),
                position: Point::new(300.0, 200.0),
            },
        ))
    };
    // A right click is not a left press: the selection stays, and the menu has its text.
    main::update(&mut local, open(ADAS), &app);
    let copy = local
        .account
        .messages
        .actions
        .menu
        .as_ref()
        .and_then(|menu| menu.copy.clone())
        .map(text_selection::SelectedText::into_string);
    assert_eq!(copy.as_deref(), Some("these"));
    assert_eq!(menu::COPY, "Copy");
    // Its Debug does not show the text.
    let printed = format!("{:?}", local.account.messages.actions.menu);
    assert!(!printed.contains("these"), "{printed}");

    main::update(&mut local, open(MINE), &app);
    assert_eq!(
        local
            .account
            .messages
            .actions
            .menu
            .as_ref()
            .and_then(|menu| menu.copy.clone()),
        None,
        "another message's menu has no Copy"
    );
}
