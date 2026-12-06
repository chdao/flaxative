//! The quick switcher modal (Daily use 35; `QuickSwitcherModal.{tsx,module.css}`): its keys,
//! what it draws, the pointer, the focus and scroll it asks of the window, and the pictures
//! it wants. The widgets run through iced's widget protocol with the software renderer: no
//! window, no GPU.

use flaxative_core::switcher::switcher;
use flaxative_core::{App, CoreEvent, SwitcherAction, UserAction};
use flaxative_ui::Local;
use flaxative_ui::keybinds::{Chord, Command, Context, Key, resolve};
use flaxative_ui::screens::main::{self, quick_switcher};
use fluxer_proto::Snowflake;
use iced::{Event, Point, mouse};

mod common;
use common::{GENERAL, GUILD, user};

mod headless;
use headless::Harness;

/// #announcements and #off-topic of Forked in the `dailyuse` READY.
const ANNOUNCEMENTS: Snowflake = Snowflake(1_554_245_923_565_993_987);
const OFF_TOPIC: Snowflake = Snowflake(1_554_245_923_565_993_995);

/// The `dailyuse` READY after visiting #off-topic, #announcements and #general of Forked
/// (#general open), the switcher open.
fn opened() -> App {
    let mut app = common::dailyuse_app();
    user(&mut app, UserAction::SelectGuild(Some(GUILD)));
    for channel in [OFF_TOPIC, ANNOUNCEMENTS, GENERAL] {
        user(&mut app, UserAction::SelectChannel(channel));
    }
    user(&mut app, UserAction::Switcher(SwitcherAction::Open));
    app
}

fn switcher_context() -> Context {
    Context {
        main: true,
        switcher_open: true,
        composer_empty: true,
        ..Context::default()
    }
}

fn apply(app: &mut App, actions: Vec<UserAction>) {
    for action in actions {
        app.apply(CoreEvent::User(action));
    }
}

/// ↑/↓ and Ctrl+N/Ctrl+P move the selection (whether the search field took the key or not),
/// Enter opens, Escape closes; the other keybinds rest while it is open.
#[test]
fn arrow_and_ctrl_np_move() {
    let ch = |c| Chord::new(Key::Char(c));
    for captured in [false, true] {
        let context = Context {
            captured,
            ..switcher_context()
        };
        let moves = [
            (Chord::new(Key::Up), SwitcherAction::Up),
            (Chord::new(Key::Down), SwitcherAction::Down),
            (ch('p').ctrl(), SwitcherAction::Up),
            (ch('n').ctrl(), SwitcherAction::Down),
            (Chord::new(Key::Enter), SwitcherAction::Select(None)),
            (Chord::new(Key::Escape), SwitcherAction::Close),
        ];
        for (chord, action) in moves {
            assert_eq!(
                resolve(chord, &context),
                Some(Command::Switcher(action)),
                "{chord:?}"
            );
        }
        for chord in [Chord::new(Key::Up).alt(), ch('u').ctrl(), ch('2').ctrl()] {
            assert_eq!(resolve(chord, &context), None, "{chord:?}");
        }
    }
    // Closed, Ctrl+P is the pins and plain arrows are nobody's.
    let closed = Context {
        switcher_open: false,
        ..switcher_context()
    };
    assert_eq!(resolve(ch('p').ctrl(), &closed), Some(Command::TogglePins));
    assert_eq!(resolve(Chord::new(Key::Down), &closed), None);

    // The store wraps over the rows.
    let mut app = opened();
    let rows: usize = switcher(&app)
        .sections
        .iter()
        .map(|section| section.rows.len())
        .sum();
    assert!(rows > 1, "the default sections list something");
    user(&mut app, UserAction::Switcher(SwitcherAction::Up));
    assert_eq!(switcher(&app).selected, Some(rows - 1));
    user(&mut app, UserAction::Switcher(SwitcherAction::Down));
    assert_eq!(switcher(&app).selected, Some(0));
}

/// The card: the search field, the sections with their headers and rows, the footer with
/// its prefix tokens; a query that matches nothing shows the empty state.
#[test]
fn draws_sections_footer_and_empty_state() {
    let mut app = opened();
    let local = Local::default();
    let model = switcher(&app);
    let mut harness = Harness::new();
    let mut frame = harness.frame(quick_switcher::view(&model, &app, &local.media));
    let texts = harness.texts(&mut frame);
    drop(frame);
    for header in model
        .sections
        .iter()
        .filter_map(|section| section.header.clone())
    {
        assert!(texts.contains(&header), "{header} in {texts:?}");
    }
    assert!(texts.contains(&"Previous channels".to_owned()), "{texts:?}");
    for row in model.sections.iter().flat_map(|section| &section.rows) {
        assert!(texts.contains(&row.title), "{} in {texts:?}", row.title);
    }
    for word in [
        quick_switcher::FOOTER_START,
        "@",
        "#",
        "!",
        "*",
        quick_switcher::FOOTER_END,
    ] {
        assert!(texts.contains(&word.to_owned()), "{word} in {texts:?}");
    }

    user(
        &mut app,
        UserAction::Switcher(SwitcherAction::Edit("zzqqxx".to_owned())),
    );
    let model = switcher(&app);
    let mut frame = harness.frame(quick_switcher::view(&model, &app, &local.media));
    let texts = harness.texts(&mut frame);
    assert!(texts.contains(&"No matches found".to_owned()), "{texts:?}");
    assert!(
        texts.contains(
            &"Try a different name or use @ / # / ! / * prefixes to filter results.".to_owned()
        ),
        "{texts:?}"
    );
}

/// The row under the pointer becomes the highlighted one only when the pointer moves onto
/// it: a press or a redraw with a still pointer changes nothing; moving within the row once
/// it is highlighted sends nothing more.
#[test]
fn hover_selects_only_when_the_pointer_moves() {
    let mut app = opened();
    let mut local = Local::default();
    let model = switcher(&app);
    assert_eq!(model.selected, Some(0));
    let mut harness = Harness::new();
    let mut frame = harness.frame(quick_switcher::view(&model, &app, &local.media));
    // The second row, under the search header.
    let (top, bottom) = quick_switcher::row_span(&model, 1);
    let rest = Point::new(100.0, quick_switcher::HEADER_HEIGHT + top + 4.0);
    let at = Point::new(120.0, quick_switcher::HEADER_HEIGHT + (top + bottom) / 2.0);
    assert_eq!(
        quick_switcher::row_at(&model, at.y - quick_switcher::HEADER_HEIGHT, 0.0),
        Some(1)
    );
    // Where the pointer rests when the switcher opens over it (any event shows it) is
    // not a move.
    let still = harness.event(
        &mut frame,
        rest,
        &Event::Window(iced::window::Event::RedrawRequested(
            std::time::Instant::now(),
        )),
    );
    let moved = harness.event(
        &mut frame,
        at,
        &Event::Mouse(mouse::Event::CursorMoved { position: at }),
    );
    assert_eq!(moved, vec![quick_switcher::Message::Pointer(at)]);
    // A click selects the row.
    let clicked = harness.click(&mut frame, at, mouse::Button::Left);
    assert!(
        clicked.contains(&quick_switcher::Message::Select(1)),
        "{clicked:?}"
    );
    drop(frame);
    for message in still {
        assert!(
            quick_switcher::update(&mut local.switcher, message, &app).is_empty(),
            "a pointer at rest moves nothing"
        );
    }
    assert_eq!(switcher(&app).selected, Some(0));
    for message in moved {
        let actions = quick_switcher::update(&mut local.switcher, message, &app);
        assert_eq!(
            format!("{actions:?}"),
            format!("{:?}", [UserAction::Switcher(SwitcherAction::Down)])
        );
        apply(&mut app, actions);
    }
    assert_eq!(switcher(&app).selected, Some(1));
    // Moving within the same row: nothing more.
    let nudged = Point::new(at.x + 5.0, at.y + 1.0);
    assert!(
        quick_switcher::update(
            &mut local.switcher,
            quick_switcher::Message::Pointer(nudged),
            &app
        )
        .is_empty()
    );
    // From the third row up to the first.
    assert_eq!(
        format!("{:?}", quick_switcher::hover_steps(Some(2), 0)),
        format!(
            "{:?}",
            [
                UserAction::Switcher(SwitcherAction::Up),
                UserAction::Switcher(SwitcherAction::Up)
            ]
        )
    );
}

/// The window's part: the search field takes the keyboard when the switcher opens and the
/// composer gets it back when it closes; another query scrolls to the top; a key that moves
/// the highlight out of view scrolls to it.
#[test]
fn focus_and_scroll_follow_the_store() {
    let mut app = common::dailyuse_app();
    user(&mut app, UserAction::SelectGuild(Some(GUILD)));
    user(&mut app, UserAction::SelectChannel(GENERAL));
    let mut state = quick_switcher::State::default();
    assert_eq!(state.sync(&app), quick_switcher::Sync::default());
    user(&mut app, UserAction::Switcher(SwitcherAction::Toggle));
    let opened = state.sync(&app);
    assert_eq!(opened.focus, Some(quick_switcher::Focus::Input));
    // Everything that matches "e", more than the scroller shows.
    user(
        &mut app,
        UserAction::Switcher(SwitcherAction::Edit("e".to_owned())),
    );
    assert_eq!(state.sync(&app).scroll, Some(0.0));
    let model = switcher(&app);
    let rows: usize = model
        .sections
        .iter()
        .map(|section| section.rows.len())
        .sum();
    let last = rows - 1;
    let (_, bottom) = quick_switcher::row_span(&model, last);
    assert!(
        bottom > quick_switcher::SCROLLER_HEIGHT,
        "{rows} rows overflow"
    );
    user(&mut app, UserAction::Switcher(SwitcherAction::Up));
    let scrolled = state.sync(&app).scroll.expect("the last row is revealed");
    assert!(
        scrolled + quick_switcher::SCROLLER_HEIGHT >= bottom,
        "{scrolled} shows the row ending at {bottom}"
    );
    user(&mut app, UserAction::Switcher(SwitcherAction::Down));
    assert_eq!(state.sync(&app).scroll, Some(0.0));
    user(&mut app, UserAction::Switcher(SwitcherAction::Close));
    assert_eq!(
        state.sync(&app).focus,
        Some(quick_switcher::Focus::Composer)
    );
}

/// While it is open, the window asks for the pictures it shows: the guilds' icons of the
/// channel rows among them.
#[test]
fn switcher_pictures_are_wanted() {
    let mut app = opened();
    let local = Local::default();
    let model = main::model(&app);
    let images = quick_switcher::images(&app);
    let (still, _) = main::media::wanted(&model, &app, &local);
    for image in &images {
        assert!(still.contains(&image.still), "{} is wanted", image.still);
    }
    user(&mut app, UserAction::Switcher(SwitcherAction::Close));
    assert!(quick_switcher::images(&app).is_empty());
}

/// A quick flick over three rows before the store answers ends on the last one: each move
/// counts from the row the window asked for, not from the older snapshot (no overshoot, no
/// wrap). A key in between counts from the store again.
#[test]
fn hovers_before_a_snapshot_end_on_the_last_row() {
    let mut app = opened();
    user(
        &mut app,
        UserAction::Switcher(SwitcherAction::Edit("a".to_owned())),
    );
    let mut state = quick_switcher::State::default();
    let _ = state.sync(&app);
    let model = switcher(&app);
    let rows: usize = model
        .sections
        .iter()
        .map(|section| section.rows.len())
        .sum();
    assert!(rows >= 5, "{rows} rows");
    let at = |index: usize| {
        let (top, bottom) = quick_switcher::row_span(&model, index);
        Point::new(100.0, quick_switcher::HEADER_HEIGHT + (top + bottom) / 2.0)
    };
    // The resting place first, then three rows: 2, 4, 3, all before a snapshot.
    let mut actions = quick_switcher::update(
        &mut state,
        quick_switcher::Message::Pointer(Point::new(1.0, 1.0)),
        &app,
    );
    for index in [2, 4, 3] {
        actions.extend(quick_switcher::update(
            &mut state,
            quick_switcher::Message::Pointer(at(index)),
            &app,
        ));
    }
    apply(&mut app, actions);
    assert_eq!(switcher(&app).selected, Some(3));
    let _ = state.sync(&app);
    // A key, then the pointer on row 1: from where the key left the store.
    state.keyed();
    user(&mut app, UserAction::Switcher(SwitcherAction::Down));
    let actions = quick_switcher::update(&mut state, quick_switcher::Message::Pointer(at(1)), &app);
    apply(&mut app, actions);
    assert_eq!(switcher(&app).selected, Some(1));
}
