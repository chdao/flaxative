//! What opens a profile popout through the real widgets (Daily use 38, spec §3.10, #218): a
//! click on a user mention (through `InlineFlow`'s text runs and their window bounds) and
//! the stream spectators popout (`StreamSpectatorsPopout.tsx`): resting on the pill's slot
//! opens it, moving into it keeps it open, a row opens that spectator's profile next to the
//! row, Shift alone mentions them instead.

use std::collections::BTreeSet;
use std::time::{Duration, Instant};

use flaxative_core::selectors::Spectator;
use flaxative_core::{ProfileAnchor, UserAction};
use flaxative_ui::Local;
use flaxative_ui::screens::main::call::{self, spectators};
use flaxative_ui::screens::main::{self, Message, expressions, messages};
use flaxative_ui::widgets::rich_text::{self, RenderCtx};
use fluxer_proto::Snowflake;
use fluxer_proto::stream::StreamKey;
use iced::{Event, Point, Rectangle, Size, mouse, window};

mod common;
mod headless;
use common::{GENERAL, GRACE, GUILD, HANGOUT, LINUS, dailyuse_app, user};
use headless::Harness;

/// `UserAction` has no `PartialEq`: compares what `Debug` prints.
macro_rules! assert_actions {
    ($left:expr, $right:expr $(,)?) => {
        assert_eq!(format!("{:?}", $left), format!("{:?}", $right))
    };
}

fn anchor(bounds: Rectangle) -> ProfileAnchor {
    ProfileAnchor {
        x: bounds.x,
        y: bounds.y,
        width: bounds.width,
        height: bounds.height,
    }
}

#[test]
fn mention_click_opens_popout() {
    let mut app = dailyuse_app();
    user(&mut app, UserAction::SelectGuild(Some(GUILD)));
    user(&mut app, UserAction::SelectChannel(GENERAL));
    let content = format!("hi <@{GRACE}>");
    let nodes = rich_text::parse_message(&content);
    let revealed = BTreeSet::new();
    let name = |_: Snowflake| "grace".to_owned();
    let none = |_: Snowflake| String::new();
    let no_color = |_: Snowflake| None;
    let ctx = RenderCtx {
        resolve_user: &name,
        resolve_channel: &none,
        resolve_role: &none,
        resolve_role_color: &no_color,
        revealed_spoilers: &revealed,
        utc_offset: time::UtcOffset::UTC,
        now_unix: 0,
        emoji: None,
        animate_emoji: false,
        display: Default::default(),
    };

    // A left click on the pill publishes grace's popout with the pill's bounds; one on the
    // plain text publishes nothing.
    let mut harness = Harness::new();
    let mut frame = harness.frame(rich_text::rich_text(&nodes, &ctx));
    let at = Point::new(40.0, 10.0);
    let pressed = harness.click(&mut frame, at, mouse::Button::Left);
    let [rich_text::Message::UserPopout { user_id, bounds }] = pressed.as_slice() else {
        panic!("{pressed:?}");
    };
    assert_eq!(*user_id, Snowflake(GRACE));
    assert!(bounds.contains(at), "{bounds:?}");
    assert!(bounds.x > 0.0 && bounds.width > 0.0, "{bounds:?}");
    let mut frame = harness.frame(rich_text::rich_text(&nodes, &ctx));
    let pressed = harness.click(&mut frame, Point::new(4.0, 10.0), mouse::Button::Left);
    assert!(pressed.is_empty(), "{pressed:?}");

    // The main screen opens it next to the pill, seen from the channel's guild.
    let mut local = Local::default();
    let actions = main::update(
        &mut local,
        Message::Messages(messages::Message::RichText {
            message: Snowflake(1),
            event: rich_text::Message::UserPopout {
                user_id: Snowflake(GRACE),
                bounds: *bounds,
            },
        }),
        &app,
    );
    assert_actions!(
        actions,
        vec![UserAction::OpenProfile {
            user_id: Snowflake(GRACE),
            guild_id: Some(GUILD),
            anchor: anchor(*bounds),
        }]
    );
}

fn stream_key() -> StreamKey {
    StreamKey::new(Some(GUILD), Some(HANGOUT), "conn-ada")
}

fn spectators_message(message: spectators::Message) -> Message {
    Message::Call(call::Message::Spectators(message))
}

#[test]
fn resting_on_the_slot_opens_the_spectators_and_moving_into_them_keeps_them_open() {
    let key = stream_key();
    let mut harness = Harness::sized(Size::new(400.0, 300.0));
    let mut frame = harness.frame(spectators::slot(&key, 2, 20.0));
    let slot = frame.node().bounds();
    let on_slot = Point::new(slot.x + 4.0, slot.y + 4.0);
    // Not before the open delay.
    let moved = harness.event(
        &mut frame,
        on_slot,
        &Event::Mouse(mouse::Event::CursorMoved { position: on_slot }),
    );
    assert!(moved.is_empty(), "{moved:?}");
    let later = Instant::now() + spectators::OPEN_DELAY + Duration::from_millis(20);
    let opened = harness.event(
        &mut frame,
        on_slot,
        &Event::Window(window::Event::RedrawRequested(later)),
    );
    let [
        call::Message::Spectators(spectators::Message::Open {
            key: opened_key,
            anchor,
        }),
    ] = opened.as_slice()
    else {
        panic!("{opened:?}");
    };
    assert_eq!(*opened_key, key);

    let app = dailyuse_app();
    let mut local = Local::default();
    let send = |local: &mut Local, message| main::update(local, spectators_message(message), &app);
    send(
        &mut local,
        spectators::Message::Open {
            key: key.clone(),
            anchor: *anchor,
        },
    );
    assert_eq!(local.spectators.open_key(), Some(&key));
    // Into the popout, then away from the slot: it stays open.
    send(&mut local, spectators::Message::CardEntered);
    send(&mut local, spectators::Message::SlotAway(key.clone()));
    assert_eq!(local.spectators.open_key(), Some(&key));
    // Back on the slot it keeps the place it opened at.
    send(
        &mut local,
        spectators::Message::Open {
            key: key.clone(),
            anchor: Rectangle::new(Point::new(300.0, 10.0), anchor.size()),
        },
    );
    assert_eq!(local.spectators.anchor(), Some(*anchor));
    // Away from both: closed.
    send(&mut local, spectators::Message::SlotAway(key.clone()));
    send(&mut local, spectators::Message::CardAway(key.clone()));
    assert_eq!(local.spectators.open_key(), None);
}

/// Escape closes the spectators popout as it closes the other popouts (the window's ladder
/// asks `State::escape` before it marks the channel read); with none open it is not
/// Escape's.
#[test]
fn escape_closes_the_spectators_popout() {
    let key = stream_key();
    let app = dailyuse_app();
    let mut local = Local::default();
    assert!(!local.spectators.escape());
    main::update(
        &mut local,
        spectators_message(spectators::Message::Open {
            key: key.clone(),
            anchor: Rectangle::new(Point::new(100.0, 40.0), Size::new(30.0, 20.0)),
        }),
        &app,
    );
    assert_eq!(local.spectators.open_key(), Some(&key));
    assert!(local.spectators.escape());
    assert_eq!(local.spectators.open_key(), None);
    assert!(!local.spectators.escape());
}

#[test]
fn the_popout_never_covers_its_slot() {
    let window = Size::new(800.0, 600.0);
    let size = Size::new(spectators::CARD_WIDTH, 120.0);
    let slot = Rectangle::new(Point::new(100.0, 40.0), Size::new(30.0, 20.0));
    // Below, aligned to its start, 8 px away.
    assert_eq!(
        spectators::place(slot, size, window),
        Point::new(100.0, 60.0 + spectators::OFFSET)
    );
    // Near the bottom: above it.
    let low = Rectangle::new(Point::new(100.0, 540.0), Size::new(30.0, 20.0));
    let at = spectators::place(low, size, window);
    assert_eq!(at.y, 540.0 - spectators::OFFSET - 120.0);
    assert!(!Rectangle::new(at, size).intersects(&low));
    // At the right edge: shifted left, still under it.
    let right = Rectangle::new(Point::new(780.0, 40.0), Size::new(14.0, 20.0));
    let at = spectators::place(right, size, window);
    assert_eq!(at.x, 800.0 - 8.0 - spectators::CARD_WIDTH);
    assert!(!Rectangle::new(at, size).intersects(&right));
}

#[test]
fn a_spectator_row_opens_their_profile_and_shift_mentions_them() {
    let key = stream_key();
    let app = dailyuse_app();
    let mut local = Local::default();
    let list = [Spectator {
        user_id: Snowflake(LINUS),
        connection_id: "conn-linus".to_owned(),
        display_name: "Linus".to_owned(),
        is_mobile: false,
    }];
    let open = |local: &mut Local| {
        main::update(
            local,
            spectators_message(spectators::Message::Open {
                key: key.clone(),
                anchor: Rectangle::new(Point::new(100.0, 40.0), Size::new(30.0, 20.0)),
            }),
            &app,
        );
    };
    open(&mut local);

    // A click on the row publishes it with the row's bounds.
    let mut harness = Harness::new();
    let mut frame = harness.frame(spectators::card(&list));
    let picked = harness.click(&mut frame, Point::new(40.0, 50.0), mouse::Button::Left);
    let [spectators::Message::Pick { user_id, bounds }] = picked.as_slice() else {
        panic!("{picked:?}");
    };
    assert_eq!(*user_id, Snowflake(LINUS));
    assert!(bounds.contains(Point::new(40.0, 50.0)), "{bounds:?}");

    // The profile opens next to the row, seen from the stream's guild; the list closes.
    let pick = spectators::Message::Pick {
        user_id: *user_id,
        bounds: *bounds,
    };
    assert_actions!(
        main::update(&mut local, spectators_message(pick.clone()), &app),
        vec![UserAction::OpenProfile {
            user_id: Snowflake(LINUS),
            guild_id: Some(GUILD),
            anchor: anchor(*bounds),
        }]
    );
    assert_eq!(local.spectators.open_key(), None);

    // With Shift alone it mentions them.
    open(&mut local);
    let _ = main::update(
        &mut local,
        Message::Expressions(expressions::Message::Modifiers(
            iced::keyboard::Modifiers::SHIFT,
        )),
        &app,
    );
    assert_actions!(
        main::update(&mut local, spectators_message(pick), &app),
        vec![UserAction::MentionUser {
            user_id: Snowflake(LINUS),
            channel_id: None,
        }]
    );
}
