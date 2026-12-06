//! A focused composer keeps the keyboard while an overlay of the main screen opens and
//! closes (#552, after #485): every overlay layer is a stack with the screen first, open or
//! not, so the screen's widget state is never rebuilt. Through iced's widget protocol with
//! the software renderer: no window, no GPU.

use flaxative_core::event::SwitcherAction;
use flaxative_core::{App, ChannelCreateAction, CoreEvent, UserAction};
use flaxative_ui::Local;
use flaxative_ui::keybinds::{self, Focus};
use flaxative_ui::screens::main::{self, ComposerAt, Message, expressions, menus, message_actions};
use iced::Point;
use iced::advanced::widget::Tree;
use iced::advanced::widget::operation::focusable;

mod common;
use common::{ADA, GENERAL, GUILD, app_with_history, message, user};

mod headless;
use headless::Harness;

const FIRST: u64 = 1_554_260_000_000_000_100;

/// #general with one message of ada's.
fn channel_app() -> App {
    app_with_history(vec![message(
        FIRST,
        ADA,
        "2026-11-11T14:00:00.000Z",
        "the first message",
    )])
}

/// The next frame of the main screen (the first without `tree`): what has the keyboard,
/// the texts drawn, and the tree for the frame after.
fn frame(
    harness: &mut Harness,
    local: &Local,
    app: &App,
    tree: Option<Tree>,
    focus: Option<&'static str>,
) -> (Focus, Vec<String>, Tree) {
    let model = main::model(app);
    let view = main::view(&model, &main::RailModel::solo(app), local, app);
    let mut frame = match tree {
        Some(tree) => harness.frame_after(view, tree),
        None => harness.frame(view),
    };
    if let Some(id) = focus {
        let _: Option<()> = harness.run(&mut frame, focusable::focus(iced::widget::Id::new(id)));
    }
    let focused = harness
        .run(&mut frame, keybinds::focused())
        .unwrap_or_default();
    let texts = harness.texts(&mut frame);
    (focused, texts, frame.into_tree())
}

/// What a step does to the window's state.
type Step = Box<dyn Fn(&mut Local, &mut App)>;

fn store(action: UserAction) -> Step {
    Box::new(move |_, app| {
        app.apply(CoreEvent::User(action.clone()));
    })
}

fn screen(message: Message) -> Step {
    Box::new(move |local, app| {
        for action in main::update(local, message.clone(), app) {
            app.apply(CoreEvent::User(action));
        }
    })
}

fn local(change: impl Fn(&mut Local) + 'static) -> Step {
    Box::new(move |local, _| change(local))
}

/// Each overlay: its name, how it opens and how it closes.
fn overlays() -> Vec<(&'static str, Step, Step)> {
    let menu_state = message_actions::menu::State {
        channel_id: GENERAL,
        message_id: fluxer_proto::Snowflake(FIRST),
        position: Point::new(400.0, 300.0),
        submenu: None,
        copy: None,
        invite: None,
    };
    vec![
        (
            "the status popout",
            store(UserAction::OpenStatusPopout),
            store(UserAction::CloseStatusPopout),
        ),
        (
            "a channel's context menu",
            screen(Message::Menus(menus::Message::Open {
                target: menus::Target::Channel(GENERAL),
                position: Point::new(120.0, 200.0),
            })),
            screen(Message::Menus(menus::Message::Close)),
        ),
        (
            "the guild's context menu",
            screen(Message::Menus(menus::Message::Open {
                target: menus::Target::Guild(GUILD),
                position: Point::new(40.0, 120.0),
            })),
            screen(Message::Menus(menus::Message::Close)),
        ),
        (
            "the add button's menu",
            local(|local| local.account.add_guild.menu = Some(Point::new(40.0, 300.0))),
            local(|local| local.account.add_guild.menu = None),
        ),
        (
            "the message menu",
            local(move |local| local.account.messages.actions.menu = Some(menu_state.clone())),
            local(|local| local.account.messages.actions.menu = None),
        ),
        (
            "the expression picker",
            local(|local| {
                local
                    .expressions
                    .toggle(GENERAL, expressions::Tab::Emojis, None)
            }),
            local(|local| {
                local
                    .expressions
                    .toggle(GENERAL, expressions::Tab::Emojis, None)
            }),
        ),
        (
            "the quick switcher",
            store(UserAction::Switcher(SwitcherAction::Open)),
            store(UserAction::Switcher(SwitcherAction::Close)),
        ),
        (
            "a user's menu",
            screen(Message::Menus(menus::Message::Open {
                target: menus::Target::User(flaxative_core::menus::UserMenuContext {
                    user_id: fluxer_proto::Snowflake(ADA),
                    guild_id: Some(GUILD),
                    channel_id: Some(GENERAL),
                    message: None,
                }),
                position: Point::new(400.0, 200.0),
            })),
            screen(Message::Menus(menus::Message::Close)),
        ),
        (
            "the full profile modal",
            store(UserAction::OpenProfileModal {
                user_id: fluxer_proto::Snowflake(ADA),
                guild_id: Some(GUILD),
                tab: flaxative_core::ProfileTab::Overview,
            }),
            store(UserAction::CloseProfileModal),
        ),
        (
            "the create channel modal",
            store(UserAction::ChannelCreate(ChannelCreateAction::Open {
                guild_id: GUILD,
                parent_id: None,
            })),
            store(UserAction::ChannelCreate(ChannelCreateAction::Close)),
        ),
    ]
}

/// #552: the composer has the keyboard after each overlay opened and closed again.
#[test]
fn the_composer_keeps_the_keyboard_while_overlays_come_and_go() {
    let mut app = channel_app();
    user(&mut app, UserAction::SelectGuild(Some(GUILD)));
    user(&mut app, UserAction::SelectChannel(GENERAL));
    let mut local = Local::default();
    local.account.messages.sync(&app);
    let mut harness = Harness::new();
    let (focused, before, mut tree) = frame(
        &mut harness,
        &local,
        &app,
        None,
        Some(ComposerAt::Channel.editor_id()),
    );
    assert_ne!(focused, Focus::default(), "the composer has the keyboard");
    for (name, open, close) in overlays() {
        open(&mut local, &mut app);
        let (_, texts, next) = frame(&mut harness, &local, &app, Some(tree), None);
        assert_ne!(texts, before, "{name} opened");
        close(&mut local, &mut app);
        let (now, _, next) = frame(&mut harness, &local, &app, Some(next), None);
        tree = next;
        assert_eq!(
            now, focused,
            "{name}: the composer lost the keyboard when it opened or closed"
        );
    }
}
