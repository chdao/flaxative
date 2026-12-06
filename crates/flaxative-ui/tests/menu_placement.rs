//! Where context menus and their submenus go, and that they stay there (#594): every menu
//! kind (message, channel, category, guild, user, DM, voice participant, and a menu shaped
//! as the thread menu) opened at each corner and edge of a small window, with the cursor
//! resting on each submenu row for several frames and then moving from that row into its
//! submenu. While the cursor rests the cards do not move from frame to frame and the
//! submenu stays open; the submenu never covers the row that opened it; and moving into
//! the submenu, across the gap and over the main card's other rows, keeps it open, as the
//! original's `safePolygon` does (`ContextMenu.tsx`, Base UI's submenu positioner:
//! `inline-end`/`start`, flipped, shifted only along its row).
//!
//! The menus run through iced's widget protocol with the software renderer, frame after
//! frame with the widget tree kept, as iced runs them ([`headless::hover_frames`]).

use flaxative_core::menus::UserMenuContext;
use flaxative_core::{App, CoreEvent, UserAction};
use flaxative_ui::Element;
use flaxative_ui::screens::main::menus::{self, Open, Target};
use flaxative_ui::screens::main::{message_actions, participant_menu};
use flaxative_ui::widgets::context_menu::{self, Item, Menu};
use fluxer_proto::Snowflake;
use iced::widget::space;
use iced::{Fill, Point, Rectangle, Size};

mod common;
mod headless;
use common::{ADA, CHARLIE, DM_ADA, GENERAL, GUILD, HANGOUT, NEW, message, user};
use headless::{Harness, MenuFrame, hover_frames};

/// The category "Lobby" of "Forked" in the `dailyuse` READY.
const LOBBY: Snowflake = Snowflake(1_554_245_919_271_026_688);
/// The connection ids of `fixtures/gateway/voice_server_update.json` and Ada's.
const MINE: &str = "amber-kestrel";
const ADAS: &str = "brisk-marten";

/// The small windows the menus are tried in.
const WINDOWS: [Size; 2] = [Size::new(640.0, 480.0), Size::new(900.0, 600.0)];
thread_local! {
    /// How many submenu rows [`run`] tried since the last [`assert_no_faults`], so that a
    /// test whose menus lost their submenus does not pass by trying nothing.
    static CHECKED: std::cell::Cell<usize> = const { std::cell::Cell::new(0) };
}

/// How many frames the cursor rests on a row.
const FRAMES: usize = 8;
/// `.contextMenu { padding; border }`: from a card's edge to its rows.
const CARD_INSET: f32 = 7.0;

/// Where the menus open in `window`: each corner, the middle of each edge, the centre.
fn anchors(window: Size) -> Vec<Point> {
    let (w, h) = (window.width, window.height);
    let xs = [4.0, w / 2.0, w - 4.0];
    let ys = [4.0, h / 2.0, h - 4.0];
    ys.iter()
        .flat_map(|&y| xs.iter().map(move |&x| Point::new(x, y)))
        .collect()
}

/// A menu under test: its view for an anchor and an open submenu, how its submenu
/// messages read, and the labels of its submenu rows with their row indices.
struct Case<'a, M> {
    name: &'static str,
    view: Box<dyn Fn(Point, Option<usize>) -> Element<'a, M> + 'a>,
    submenu_of: fn(&M) -> Option<Option<usize>>,
    submenus: Vec<(usize, String)>,
}

/// Whether `shown` is `label`, whole or ellipsised.
fn shows(shown: &str, label: &str) -> bool {
    shown == label
        || shown
            .strip_suffix('…')
            .is_some_and(|start| label.starts_with(start.trim_end()))
}

fn overlaps(a: Rectangle, b: Rectangle) -> bool {
    // Touching edges do not count; half a pixel of rounding neither.
    a.x + 0.5 < b.x + b.width
        && b.x + 0.5 < a.x + a.width
        && a.y + 0.5 < b.y + b.height
        && b.y + 0.5 < a.y + a.height
}

fn center(rect: Rectangle) -> Point {
    Point::new(rect.x + rect.width / 2.0, rect.y + rect.height / 2.0)
}

/// Runs `case` in every window at every anchor and returns what went wrong, one line each.
fn run<M>(case: &Case<'_, M>) -> Vec<String> {
    let mut faults = Vec::new();
    for window in WINDOWS {
        let mut harness = Harness::sized(window);
        for anchor in anchors(window) {
            let view = |open| (case.view)(anchor, open);
            for (index, label) in &case.submenus {
                CHECKED.with(|checked| checked.set(checked.get() + 1));
                let at = format!(
                    "{} {}x{} at ({}, {}) row {label:?}",
                    case.name, window.width, window.height, anchor.x, anchor.y
                );
                // The row, from its label in the closed menu.
                let mut closed = harness.frame(view(None));
                let main = harness.menu_cards(&mut closed)[0];
                let Some((_, text)) = harness
                    .placed_texts(&mut closed)
                    .into_iter()
                    .find(|(shown, bounds)| shows(shown, label) && main.contains(center(*bounds)))
                else {
                    faults.push(format!("{at}: row not found"));
                    continue;
                };
                let row = Rectangle::new(
                    Point::new(main.x + CARD_INSET, center(text).y - 16.0),
                    Size::new(main.width - 2.0 * CARD_INSET, 32.0),
                );
                if row.y + row.height > window.height || row.y < 0.0 {
                    // A row past the window's edge (a menu taller than the window).
                    faults.push(format!("{at}: row {row:?} outside the window"));
                    continue;
                }
                let cursor = Point::new(row.x + 30.0, center(row).y);

                // The cursor rests on the row.
                let frames =
                    hover_frames(&mut harness, view, case.submenu_of, None, &[cursor], FRAMES);
                faults.extend(rest_faults(&at, &frames, *index, main, row));

                // The cursor goes from the row into the submenu, in a straight line from
                // the row's middle to the submenu's middle.
                let Some(sub) = frames.last().and_then(|frame| frame.cards.get(1)).copied() else {
                    continue;
                };
                let start = center(row);
                let end = center(sub);
                let mut path = vec![cursor];
                path.extend((0..=16).map(|step| {
                    let t = step as f32 / 16.0;
                    Point::new(
                        start.x + (end.x - start.x) * t,
                        start.y + (end.y - start.y) * t,
                    )
                }));
                let moved = hover_frames(
                    &mut harness,
                    view,
                    case.submenu_of,
                    None,
                    &path,
                    path.len() + 3,
                );
                if let Some(closed) = moved
                    .iter()
                    .skip(2)
                    .position(|frame| frame.open != Some(*index))
                {
                    faults.push(format!(
                        "{at}: moving into the submenu closed it at step {} (cursor {:?})",
                        closed + 2,
                        path[(closed + 1).min(path.len() - 1)]
                    ));
                }
            }
        }
    }
    faults
}

/// What went wrong while the cursor rested on row `index` (`row`) of a menu whose closed
/// main card was `main`.
fn rest_faults(
    at: &str,
    frames: &[MenuFrame],
    index: usize,
    main: Rectangle,
    row: Rectangle,
) -> Vec<String> {
    let mut faults = Vec::new();
    let opens: Vec<Option<usize>> = frames.iter().map(|frame| frame.open).collect();
    if opens[1..].iter().any(|open| *open != Some(index)) {
        faults.push(format!("{at}: submenu open/closed by frame {opens:?}"));
    }
    for (number, frame) in frames.iter().enumerate() {
        if frame.cards.first() != Some(&main) {
            faults.push(format!(
                "{at}: frame {number}: main card {:?}, opened at {main:?}",
                frame.cards.first()
            ));
            break;
        }
    }
    let subs: Vec<Rectangle> = frames
        .iter()
        .filter_map(|frame| frame.cards.get(1).copied())
        .collect();
    if subs.windows(2).any(|pair| pair[0] != pair[1]) {
        faults.push(format!("{at}: submenu moved between frames: {subs:?}"));
    }
    if let Some(sub) = subs.first()
        && overlaps(*sub, row)
    {
        faults.push(format!("{at}: submenu {sub:?} covers its row {row:?}"));
    }
    faults
}

fn assert_no_faults(faults: Vec<String>) {
    assert!(
        !faults.is_empty() || CHECKED.with(|checked| checked.get() > 0),
        "no submenu row was tried"
    );
    CHECKED.with(|checked| checked.set(0));
    assert!(
        faults.is_empty(),
        "{} faults:\n{}",
        faults.len(),
        faults.join("\n")
    );
}

// --- Menus ------------------------------------------------------------------------------

/// The `dailyuse` scenario in #general of "Forked", with a message from Ada.
fn app() -> App {
    let mut app = common::dailyuse_app();
    user(&mut app, UserAction::SelectGuild(Some(GUILD)));
    user(&mut app, UserAction::SelectChannel(GENERAL));
    app.apply(CoreEvent::Api(flaxative_core::ApiResult::Messages {
        channel_id: GENERAL,
        before: None,
        items: vec![message(NEW, ADA, "2026-11-14T10:00:00Z", "hello there")],
    }));
    app
}

fn menus_submenu(message: &menus::Message) -> Option<Option<usize>> {
    match message {
        menus::Message::Submenu(index) => Some(*index),
        _ => None,
    }
}

/// The submenu rows of `items`.
fn submenus<M>(items: &[Item<'_, M>]) -> Vec<(usize, String)> {
    items
        .iter()
        .enumerate()
        .filter_map(|(index, item)| match item {
            Item::Submenu { label, .. } => Some((index, label.clone())),
            _ => None,
        })
        .collect()
}

/// The channel, category, guild, user or DM menu of `target`.
fn store_menu<'a>(app: &'a App, name: &'static str, target: Target) -> Case<'a, menus::Message> {
    let items = menus::items(&menus::model(app, target), |message| message);
    Case {
        name,
        view: Box::new(move |anchor, open| {
            let mut state = menus::State::default();
            state.open = Some(Open {
                target,
                position: anchor,
                top_right: false,
                submenu: open,
                mark_read: None,
            });
            let over = menus::over(space().width(Fill).height(Fill).into(), &state, app, 0);
            over.map(|message| match message {
                flaxative_ui::screens::main::Message::Menus(message) => message,
                _ => menus::Message::Close,
            })
        }),
        submenu_of: menus_submenu,
        submenus: submenus(&items),
    }
}

#[test]
fn channel_menus_stay_put() {
    let app = app();
    let mut faults = Vec::new();
    for (name, target) in [
        ("channel", Target::Channel(GENERAL)),
        ("voice channel", Target::Channel(HANGOUT)),
        ("category", Target::Category(LOBBY)),
        ("guild", Target::Guild(GUILD)),
    ] {
        let case = store_menu(&app, name, target);
        faults.extend(run(&case));
    }
    assert_no_faults(faults);
}

#[test]
fn user_and_dm_menus_stay_put() {
    let app = app();
    let mut faults = Vec::new();
    for (name, target) in [
        (
            "user",
            Target::User(UserMenuContext {
                user_id: Snowflake(ADA),
                guild_id: Some(GUILD),
                channel_id: Some(GENERAL),
                message: Some((GENERAL, Snowflake(NEW))),
            }),
        ),
        ("dm", Target::Dm(DM_ADA)),
    ] {
        let case = store_menu(&app, name, target);
        faults.extend(run(&case));
    }
    assert_no_faults(faults);
}

#[test]
fn message_menu_stays_put() {
    let app = app();
    let model = message_actions::menu::model(&app, GENERAL, Snowflake(NEW));
    let submenus = model
        .groups
        .iter()
        .flatten()
        .filter(|row| {
            matches!(
                row.kind,
                message_actions::menu::RowKind::AddReaction(_)
                    | message_actions::menu::RowKind::RemoveReactions(_)
            )
        })
        .map(|row| row.label.to_owned())
        .collect::<Vec<_>>();
    assert!(!submenus.is_empty());
    // The row indices as the widget counts them: separators between groups.
    let mut rows = Vec::new();
    let mut index = 0;
    for (group, entries) in model.groups.iter().enumerate() {
        if group > 0 {
            index += 1;
        }
        for entry in entries {
            if submenus.contains(&entry.label.to_owned()) {
                rows.push((index, entry.label.to_owned()));
            }
            index += 1;
        }
    }
    let app = &app;
    let case = Case {
        name: "message",
        view: Box::new(move |anchor, open| {
            let state = message_actions::menu::State {
                channel_id: GENERAL,
                message_id: Snowflake(NEW),
                position: anchor,
                submenu: open,
                copy: None,
                invite: None,
            };
            message_actions::menu::over(
                space().width(Fill).height(Fill).into(),
                app,
                &state,
                None,
                |message| message,
            )
        }),
        submenu_of: |message| match message {
            message_actions::Message::Submenu(index) => Some(*index),
            _ => None,
        },
        submenus: rows,
    };
    assert_no_faults(run(&case));
}

/// In #Hangout with Ada.
fn in_call() -> App {
    let mut app = app();
    user(
        &mut app,
        UserAction::JoinVoice {
            guild_id: Some(GUILD),
            channel_id: HANGOUT,
        },
    );
    let frame: serde_json::Value = serde_json::from_str(include_str!(
        "../../../fixtures/gateway/voice_server_update.json"
    ))
    .expect("fixture frame");
    let event = fluxer_proto::gateway::GatewayEvent::from_dispatch(
        "VOICE_SERVER_UPDATE",
        frame["d"].clone(),
    )
    .expect("a voice server update");
    app.apply(CoreEvent::Gateway(event));
    app.apply(CoreEvent::Voice(flaxative_core::VoiceEvent::Connected));
    common::voice_update(&mut app, common::voice_state(CHARLIE, MINE));
    common::voice_update(&mut app, common::voice_state(ADA, ADAS));
    app
}

#[test]
fn participant_menu_stays_put() {
    let app = in_call();
    let model = participant_menu::model(&app, Snowflake(ADA), Some(ADAS));
    let model = &model;
    let case = Case {
        name: "participant",
        view: Box::new(move |anchor, open| {
            participant_menu::view(
                space().width(Fill).height(Fill).into(),
                model,
                &participant_menu::State {
                    user_id: Snowflake(ADA),
                    connection_id: Some(ADAS.to_owned()),
                    position: anchor,
                    submenu: open,
                    surface: participant_menu::Surface::List,
                },
            )
        }),
        submenu_of: |message| match message {
            flaxative_ui::screens::main::Message::ParticipantMenu(
                participant_menu::Message::Submenu(index),
            ) => Some(*index),
            _ => None,
        },
        submenus: participant_submenus(model),
    };
    assert_no_faults(run(&case));
}

/// The submenu rows of the participant menu, by building its items.
fn participant_submenus(model: &participant_menu::MenuModel) -> Vec<(usize, String)> {
    let mut rows = Vec::new();
    let mut index = 0;
    for (group, entries) in model.groups.iter().enumerate() {
        if group > 0 {
            index += 1;
        }
        for entry in entries {
            match entry {
                participant_menu::Entry::Submenu { label, .. } => {
                    rows.push((index, (*label).to_owned()));
                }
                participant_menu::Entry::MoveTo(_) => {
                    rows.push((index, model.move_label.to_owned()))
                }
                _ => {}
            }
            index += 1;
        }
    }
    rows
}

#[derive(Clone, Debug, PartialEq)]
enum Msg {
    Close,
    Submenu(Option<usize>),
    Act,
}

fn action(label: &str) -> Item<'static, Msg> {
    Item::Action {
        label: label.to_owned(),
        on_press: Msg::Act,
        danger: false,
        hint: None,
        disabled: false,
        icon: None,
    }
}

/// A menu shaped as the thread menu (`threads/menu.rs`): actions, the notification and mute
/// submenus, a wide submenu and a long one.
fn thread_items() -> Vec<Item<'static, Msg>> {
    let sub = |label: &str, rows: Vec<Item<'static, Msg>>| Item::Submenu {
        label: label.to_owned(),
        items: rows,
        on_press: None,
    };
    vec![
        action("Mark as read"),
        Item::Separator,
        action("Copy link"),
        action("Open thread"),
        sub(
            "Notification settings",
            vec![
                action("Use parent channel setting"),
                action("All messages"),
                action("Only @mentions"),
                action("Nothing"),
            ],
        ),
        sub(
            "Mute thread",
            [
                "For 15 minutes",
                "For 1 hour",
                "For 3 hours",
                "For 8 hours",
                "For 24 hours",
                "Until I turn it back on",
            ]
            .into_iter()
            .map(action)
            .collect(),
        ),
        sub(
            "A wide one",
            vec![action(
                "A submenu row far wider than any of the main card's rows could ever be",
            )],
        ),
        sub(
            "A long one",
            (0..14).map(|n| action(&format!("Row {n}"))).collect(),
        ),
        Item::Separator,
        action("Leave thread"),
        action("Copy thread ID"),
    ]
}

#[test]
fn thread_shaped_menu_stays_put() {
    let case = Case {
        name: "thread",
        view: Box::new(|anchor, open| {
            context_menu::view(
                space().width(Fill).height(Fill),
                Menu {
                    items: thread_items(),
                    anchor,
                    open_submenu: open,
                    on_submenu: Box::new(Msg::Submenu),
                    on_close: Msg::Close,
                },
            )
        }),
        submenu_of: |message| match message {
            Msg::Submenu(index) => Some(*index),
            _ => None,
        },
        submenus: submenus(&thread_items()),
    };
    assert_no_faults(run(&case));
}

/// The thread-shaped menu at `anchor` with `open` open.
fn thread_menu(anchor: Point, open: Option<usize>) -> Element<'static, Msg> {
    context_menu::view(
        space().width(Fill).height(Fill),
        Menu {
            items: thread_items(),
            anchor,
            open_submenu: open,
            on_submenu: Box::new(Msg::Submenu),
            on_close: Msg::Close,
        },
    )
}

fn thread_submenu(message: &Msg) -> Option<Option<usize>> {
    match message {
        Msg::Submenu(index) => Some(*index),
        _ => None,
    }
}

/// The main card's row `index` of the thread-shaped menu at `anchor` (rows of 32 px but
/// the 9 px separator at index 1).
fn thread_row(main: Rectangle, index: usize) -> Rectangle {
    let top = main.y + CARD_INSET + 32.0 * index as f32 - if index > 1 { 23.0 } else { 0.0 };
    Rectangle::new(
        Point::new(main.x + CARD_INSET, top),
        Size::new(main.width - 2.0 * CARD_INSET, 32.0),
    )
}

#[test]
fn leaving_the_way_to_the_submenu_still_closes_it() {
    let mut harness = Harness::sized(WINDOWS[1]);
    let anchor = Point::new(100.0, 100.0);
    let view = |open| thread_menu(anchor, open);
    let mut first = harness.frame(view(None));
    let main = harness.menu_cards(&mut first)[0];
    // "Mute thread" (row 5); straight down from its left end to "A wide one" (row 6): away
    // from the submenu on the right, so that row is hovered and the submenu closes.
    let mute = thread_row(main, 5);
    let wide = thread_row(main, 6);
    let x = mute.x + 10.0;
    let frames = hover_frames(
        &mut harness,
        view,
        thread_submenu,
        None,
        &[
            Point::new(x, mute.y + 16.0),
            Point::new(x, mute.y + 30.0),
            Point::new(x, wide.y + 16.0),
        ],
        6,
    );
    let opens: Vec<_> = frames.iter().map(|frame| frame.open).collect();
    assert_eq!(opens[1], Some(5), "{opens:?}");
    // "A wide one" is a submenu row itself: hovering it opens its own submenu.
    assert_eq!(opens.last(), Some(&Some(6)), "{opens:?}");

    // Into the submenu, then back onto a plain row of the main card: the submenu closes.
    let rested = hover_frames(
        &mut harness,
        view,
        thread_submenu,
        None,
        &[Point::new(x, mute.y + 16.0)],
        3,
    );
    let sub = rested.last().expect("frames").cards[1];
    let copy = thread_row(main, 2);
    let frames = hover_frames(
        &mut harness,
        view,
        thread_submenu,
        None,
        &[
            Point::new(x, mute.y + 16.0),
            Point::new(mute.x + mute.width - 2.0, mute.y + 16.0),
            Point::new(sub.x + 20.0, sub.y + 16.0),
            Point::new(sub.x + 20.0, sub.y + 40.0),
            Point::new(copy.x + copy.width - 10.0, copy.y + 16.0),
        ],
        8,
    );
    let opens: Vec<_> = frames.iter().map(|frame| frame.open).collect();
    assert_eq!(&opens[1..5], &[Some(5); 4], "{opens:?}");
    assert_eq!(opens.last(), Some(&None), "{opens:?}");
}

#[test]
fn window_resize_places_the_menu_again() {
    let anchor = Point::new(400.0, 100.0);
    let mut wide = Harness::sized(WINDOWS[1]);
    let mut frame = wide.frame(thread_menu(anchor, Some(5)));
    let [main, sub] = wide.menu_cards(&mut frame)[..] else {
        panic!("two cards");
    };
    // Room on the right in 900 px: the menu at the cursor, the submenu on its right.
    assert!((main.x - 400.0).abs() < 0.5, "{main:?}");
    assert!(sub.x > main.x + main.width, "{sub:?}");

    // The same tree in a 640 px window: the submenu is placed again, on the left where
    // there is room.
    let tree = frame.into_tree();
    let mut narrow = Harness::sized(WINDOWS[0]);
    let mut frame = narrow.frame_after(thread_menu(anchor, Some(5)), tree);
    let [main, sub] = narrow.menu_cards(&mut frame)[..] else {
        panic!("two cards");
    };
    assert!((main.x - 400.0).abs() < 0.5, "{main:?}");
    assert!(sub.x + sub.width <= main.x, "{sub:?}");
}
