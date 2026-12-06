//! The hover bar of a message under the modals (#646), through iced's widget protocol with
//! the software renderer: no window, no GPU.
//!
//! The bar is an iced overlay (it sticks out above its row), which a stack draws over every
//! layer; it belongs to the message list, so with a modal open (the quick switcher's, or any
//! other) nothing of the screen under it floats, and the pointer leaving the message takes
//! the bar away.

use flaxative_core::{App, SwitcherAction, UserAction};
use flaxative_ui::Local;
use flaxative_ui::screens::main::media::Hovered;
use flaxative_ui::screens::main::{self, Message};
use fluxer_proto::Snowflake;
use iced::advanced::widget::Tree;
use iced::{Event, Point, Rectangle, mouse};

mod common;
use common::{ADA, app_with_history, message, user};

mod headless;
use headless::Harness;

const PROFILE: &str = include_str!("../../../fixtures/rest/user_profile.json");
const FIRST: u64 = 1_554_260_000_000_000_100;
const SECOND: u64 = 1_554_260_000_000_000_101;

fn app() -> App {
    app_with_history(vec![
        message(FIRST, ADA, "2026-11-11T14:00:00.000Z", "the first message"),
        message(
            SECOND,
            ADA,
            "2026-11-11T15:30:00.000Z",
            "the second message",
        ),
    ])
}

fn center(rect: Rectangle) -> Point {
    Point::new(rect.x + rect.width / 2.0, rect.y + rect.height / 2.0)
}

/// Moves the pointer to `at` over the frame built from `tree` (a fresh one without), hands
/// what the widgets published to `main::update` and returns the tree for the next frame.
fn move_to(
    harness: &mut Harness,
    local: &mut Local,
    app: &App,
    tree: Option<Tree>,
    at: Point,
) -> Tree {
    let model = main::model(app);
    let mut frame = match tree {
        Some(tree) => harness.frame_after(
            main::view(&model, &main::RailModel::solo(app), local, app),
            tree,
        ),
        None => harness.frame(main::view(&model, &main::RailModel::solo(app), local, app)),
    };
    let published: Vec<Message> = harness.event(
        &mut frame,
        at,
        &Event::Mouse(mouse::Event::CursorMoved { position: at }),
    );
    let tree = frame.into_tree();
    for message in published {
        let _ = main::update(local, message, app);
    }
    tree
}

/// Where `text` is drawn in a frame of the main screen.
fn text_at(harness: &mut Harness, local: &Local, app: &App, text: &str) -> Rectangle {
    let model = main::model(app);
    let mut frame = harness.frame(main::view(&model, &main::RailModel::solo(app), local, app));
    harness
        .placed(&mut frame)
        .into_iter()
        .find(|(shown, _)| shown == text)
        .map(|(_, bounds)| bounds)
        .unwrap_or_else(|| panic!("{text:?} is not drawn"))
}

/// What a frame of the main screen draws.
fn texts(harness: &mut Harness, local: &Local, app: &App) -> Vec<String> {
    let model = main::model(app);
    let mut frame = harness.frame(main::view(&model, &main::RailModel::solo(app), local, app));
    harness.texts(&mut frame)
}

/// Whether anything of the frame floats (the hover bar, a tooltip).
fn floats(harness: &mut Harness, local: &Local, app: &App) -> bool {
    let model = main::model(app);
    let mut frame = harness.frame(main::view(&model, &main::RailModel::solo(app), local, app));
    harness.overlay(&mut frame).is_some()
}

/// #646: the pointer on a message shows its bar; moving it off the message, onto the rest
/// of the list, takes the bar away.
#[test]
fn the_bar_goes_when_the_pointer_leaves_the_message() {
    let app = app();
    let mut local = Local::default();
    let mut harness = Harness::new();
    // The second message's time, in its header.
    let second = text_at(&mut harness, &local, &app, "3:30 PM");

    let tree = move_to(&mut harness, &mut local, &app, None, center(second));
    assert!(local.media.is_hovered(Hovered::Message(Snowflake(SECOND))));
    assert!(
        floats(&mut harness, &local, &app),
        "the hovered message's bar"
    );

    // Up into the list, above the messages.
    let away = Point::new(second.x, 220.0);
    let _ = move_to(&mut harness, &mut local, &app, Some(tree), away);
    assert!(!local.media.is_hovered(Hovered::Message(Snowflake(SECOND))));
    assert_eq!(local.account.messages.actions.bar_hovered, None);
    assert!(
        !floats(&mut harness, &local, &app),
        "the bar stays after the pointer left the message"
    );
}

/// #646: with the quick switcher open, the bar of the message the pointer is on is not
/// drawn over its backdrop and card: nothing of the screen under it floats.
#[test]
fn the_bar_is_under_the_quick_switcher() {
    let mut app = app();
    let mut local = Local::default();
    let mut harness = Harness::new();
    let second = text_at(&mut harness, &local, &app, "3:30 PM");
    let tree = move_to(&mut harness, &mut local, &app, None, center(second));
    assert!(
        floats(&mut harness, &local, &app),
        "the hovered message's bar"
    );

    user(&mut app, UserAction::Switcher(SwitcherAction::Open));
    assert!(app.switcher.open);
    assert!(
        !floats(&mut harness, &local, &app),
        "something of the screen is drawn over the quick switcher"
    );
    // The pointer, now over the backdrop, leaves the message.
    let _ = move_to(&mut harness, &mut local, &app, Some(tree), center(second));
    assert!(!local.media.is_hovered(Hovered::Message(Snowflake(SECOND))));
}

/// #646: the same under any other modal of the main screen (here "Add a community").
#[test]
fn the_bar_is_under_any_modal() {
    let mut app = app();
    let mut local = Local::default();
    let mut harness = Harness::new();
    let second = text_at(&mut harness, &local, &app, "3:30 PM");
    let _ = move_to(&mut harness, &mut local, &app, None, center(second));
    assert!(
        floats(&mut harness, &local, &app),
        "the hovered message's bar"
    );

    user(
        &mut app,
        UserAction::AddGuild(flaxative_core::AddGuildAction::Open(
            flaxative_core::AddGuildStep::Landing,
        )),
    );
    assert!(!main::open_modals(&local, &app).is_empty());
    assert!(
        !floats(&mut harness, &local, &app),
        "something of the screen is drawn over the modal"
    );
}

/// What opens each menu and popout of the main screen, for [`the_bar_is_under_every_menu`].
fn openers() -> Vec<(&'static str, Message)> {
    use flaxative_ui::screens::main::{
        expressions, menus, message_actions, messages, status_popout,
    };
    let at = Point::new(400.0, 200.0);
    let bounds = Rectangle::new(at, iced::Size::new(40.0, 20.0));
    vec![
        (
            "message menu",
            Message::Messages(messages::Message::Actions(
                message_actions::Message::OpenMenu {
                    channel_id: common::GENERAL,
                    message_id: Snowflake(SECOND),
                    position: at,
                },
            )),
        ),
        (
            "channel menu",
            Message::Menus(menus::Message::Open {
                target: menus::Target::Channel(common::GENERAL),
                position: at,
            }),
        ),
        (
            "guild menu",
            Message::Menus(menus::Message::Open {
                target: menus::Target::Guild(common::GUILD),
                position: at,
            }),
        ),
        (
            "user menu",
            Message::Messages(messages::Message::OpenUserMenu {
                user_id: Snowflake(ADA),
                channel_id: common::GENERAL,
                message: Some(Snowflake(SECOND)),
                position: at,
            }),
        ),
        (
            "participant menu",
            Message::OpenParticipantMenu {
                user_id: Snowflake(ADA),
                connection_id: None,
                position: at,
            },
        ),
        (
            "status popout",
            Message::StatusPopout(status_popout::Message::Open(bounds)),
        ),
        (
            "profile popout",
            Message::OpenProfile {
                user_id: Snowflake(ADA),
                guild_id: Some(common::GUILD),
                bounds,
            },
        ),
        (
            "expression picker",
            Message::Expressions(expressions::Message::Open {
                target: flaxative_core::chat::PickTarget::Reaction {
                    channel_id: common::GENERAL,
                    message_id: Snowflake(SECOND),
                },
                anchor: Some(bounds),
            }),
        ),
        ("pins popout", Message::TogglePins),
    ]
}

/// #660: with a context menu or a popout open, the bar of the message the pointer was on
/// is not drawn over it: nothing of the screen under the menu floats. Every menu kind of
/// the main screen and its popouts.
#[test]
fn the_bar_is_under_every_menu() {
    let mut failed = Vec::new();
    for (name, open) in openers() {
        let mut app = app();
        let mut local = Local::default();
        let mut harness = Harness::new();
        let second = text_at(&mut harness, &local, &app, "3:30 PM");
        let _ = move_to(&mut harness, &mut local, &app, None, center(second));
        assert!(
            floats(&mut harness, &local, &app),
            "the hovered message's bar ({name})"
        );
        let before = texts(&mut harness, &local, &app);
        for action in main::update(&mut local, open, &app) {
            user(&mut app, action);
        }
        if name == "profile popout" {
            let profile: fluxer_proto::UserProfileResponse =
                serde_json::from_str(PROFILE).expect("profile fixture");
            app.apply(flaxative_core::CoreEvent::Api(
                flaxative_core::ApiResult::Profile {
                    user_id: Snowflake(ADA),
                    guild_id: Some(common::GUILD),
                    profile: Box::new(profile),
                },
            ));
        }
        assert_ne!(
            texts(&mut harness, &local, &app),
            before,
            "the {name} did not open"
        );
        if floats(&mut harness, &local, &app) {
            failed.push(name);
        }
    }
    assert!(
        failed.is_empty(),
        "something of the screen is drawn over these: {failed:?}"
    );
}
