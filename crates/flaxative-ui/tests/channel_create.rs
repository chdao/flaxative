//! "Create channel" and "Create category" (#663), against the devserver `dailyuse`
//! scenario's READY with `MANAGE_CHANNELS` given to the user's role: each way in (the guild
//! menu of the header and the rail, the channel list's menu, a category's "+"), the
//! modals' rows and fields, the errors under them, and what each control tells the store.
//!
//! The pictures are the `channel_create` and `category_create` screenshot tests.

mod common;
mod headless;

use common::dailyuse::{LOBBY, grant_manage_channels};
use common::{GENERAL, GUILD, dailyuse_app, user};
use flaxative_core::channel_create::create_modal;
use flaxative_core::menus::MenuRow;
use flaxative_core::{App, ChannelCreateAction, CoreError, CoreEvent, Effect, UserAction};
use flaxative_ui::Local;
use flaxative_ui::screens::main::menus::{self, Target};
use flaxative_ui::screens::main::modals::channel_create;
use flaxative_ui::screens::main::{self, Message, Modal};
use fluxer_proto::{ChannelType, Snowflake};
use headless::Harness;
use iced::{Event, Point, mouse};

/// `UserAction` has no `PartialEq`: compares what `Debug` prints.
macro_rules! assert_actions {
    ($left:expr, $right:expr $(,)?) => {
        assert_eq!(format!("{:?}", $left), format!("{:?}", $right))
    };
}

/// Forked with #general open; with `manage`, the user may manage channels.
fn forked(manage: bool) -> App {
    let mut app = dailyuse_app();
    if manage {
        grant_manage_channels(&mut app);
    }
    user(&mut app, UserAction::SelectGuild(Some(GUILD)));
    user(&mut app, UserAction::SelectChannel(GENERAL));
    app
}

/// What the main screen tells the store for `message`, which the store then hears; the
/// effects of the last action.
fn tell(local: &mut Local, app: &mut App, message: Message) -> (Vec<UserAction>, Vec<Effect>) {
    let actions = main::update(local, message, app);
    let mut effects = Vec::new();
    for action in &actions {
        effects = app.apply(CoreEvent::User(action.clone()));
    }
    (actions, effects)
}

fn create(message: channel_create::Message) -> Message {
    Message::ChannelCreate(message)
}

/// The labels of every text the main screen draws now.
fn screen_texts(app: &App, local: &Local) -> Vec<String> {
    let model = main::model(app);
    let mut harness = Harness::new();
    let mut frame = harness.frame(main::view(&model, &main::RailModel::solo(app), local, app));
    harness.texts(&mut frame)
}

/// The row labelled `label` of the open menu, by its index among the drawn rows.
fn row_of(app: &App, target: Target, label: &str) -> Option<usize> {
    menus::model(app, target)
        .flatten()
        .iter()
        .position(|row| matches!(row, MenuRow::Item(item) if item.label == label))
}

/// The first place a right press on the main screen opens `target`'s menu, scanning the
/// column `x` downwards.
fn right_press_for(app: &App, local: &Local, x: f32, target: Target) -> Option<Point> {
    right_presses_for(app, local, x, target).into_iter().next()
}

/// Every place (every 2 px) of the column `x` where a right press opens `target`'s menu.
fn right_presses_for(app: &App, local: &Local, x: f32, target: Target) -> Vec<Point> {
    let model = main::model(app);
    let mut harness = Harness::new();
    let mut frame = harness.frame(main::view(&model, &main::RailModel::solo(app), local, app));
    (0u16..720).step_by(2).filter_map(|y| {
        let at = Point::new(x, f32::from(y));
        harness
            .event(
                &mut frame,
                at,
                &Event::Mouse(mouse::Event::ButtonPressed(mouse::Button::Right)),
            )
            .into_iter()
            .any(|message| {
                matches!(message, Message::Menus(menus::Message::Open { target: t, .. }) if t == target)
            })
            .then_some(at)
    })
    .collect()
}

/// The messages of left clicks along the row at `y`, from the sidebar's right edge leftwards.
fn clicks_along(app: &App, local: &Local, y: f32) -> Vec<(f32, Vec<Message>)> {
    let model = main::model(app);
    let mut harness = Harness::new();
    let mut frame = harness.frame(main::view(&model, &main::RailModel::solo(app), local, app));
    (80u16..400)
        .rev()
        .step_by(2)
        .map(|x| {
            let at = Point::new(f32::from(x), y);
            (
                f32::from(x),
                harness.click(&mut frame, at, mouse::Button::Left),
            )
        })
        .collect()
}

#[test]
fn guild_menu_opens_the_channel_modal() {
    let mut app = forked(true);
    let mut local = Local::default();
    // The guild header, as the rail icon: the same menu.
    let _ = tell(
        &mut local,
        &mut app,
        Message::Menus(menus::Message::Open {
            target: Target::Guild(GUILD),
            position: Point::new(150.0, 24.0),
        }),
    );
    let row = row_of(&app, Target::Guild(GUILD), "Create channel").expect("a Create channel row");
    assert_eq!(
        row_of(&app, Target::Guild(GUILD), "Create category"),
        Some(row + 1)
    );
    let (told, _) = tell(
        &mut local,
        &mut app,
        Message::Menus(menus::Message::Pick(row)),
    );
    assert_actions!(
        told,
        [UserAction::ChannelCreate(ChannelCreateAction::Open {
            guild_id: GUILD,
            parent_id: None
        })]
    );
    assert_eq!(main::open_modals(&local, &app), [Modal::ChannelCreate]);
    let texts = screen_texts(&app, &local);
    for expected in [
        "Create channel",
        "Channel type",
        "Text",
        "Send messages, images, GIFs and emoji",
        "Voice",
        "Hang out with voice, video and screen share",
        "Announcement",
        "Post updates other communities can follow",
        "Link",
        "Shortcut to an external website",
        "Forum",
        "Media",
        "Channel name",
        "Cancel",
    ] {
        assert!(
            texts.iter().any(|text| text == expected),
            "{expected:?} in {texts:?}"
        );
    }
    // The title and the button.
    assert_eq!(
        texts
            .iter()
            .filter(|text| *text == "Create channel")
            .count(),
        2,
        "{texts:?}"
    );
    assert!(!texts.iter().any(|text| text == "URL"), "{texts:?}");

    // Cancel closes it.
    let (told, _) = tell(&mut local, &mut app, create(channel_create::Message::Close));
    assert_actions!(
        told,
        [UserAction::ChannelCreate(ChannelCreateAction::Close)]
    );
    assert!(main::open_modals(&local, &app).is_empty());
}

#[test]
fn guild_menu_opens_the_category_modal_and_creates() {
    let mut app = forked(true);
    let mut local = Local::default();
    let _ = tell(
        &mut local,
        &mut app,
        Message::Menus(menus::Message::Open {
            target: Target::Guild(GUILD),
            position: Point::new(150.0, 24.0),
        }),
    );
    let row = row_of(&app, Target::Guild(GUILD), "Create category").expect("a row");
    let (told, _) = tell(
        &mut local,
        &mut app,
        Message::Menus(menus::Message::Pick(row)),
    );
    assert_actions!(
        told,
        [UserAction::ChannelCreate(
            ChannelCreateAction::OpenCategory { guild_id: GUILD }
        )]
    );
    let texts = screen_texts(&app, &local);
    assert_eq!(
        texts
            .iter()
            .filter(|text| *text == "Create category")
            .count(),
        2,
        "{texts:?}"
    );
    assert!(texts.iter().any(|text| text == "Name"), "{texts:?}");
    assert!(
        !texts.iter().any(|text| text == "Channel type"),
        "{texts:?}"
    );

    let _ = tell(
        &mut local,
        &mut app,
        create(channel_create::Message::Name("Events".to_owned())),
    );
    let (told, effects) = tell(
        &mut local,
        &mut app,
        create(channel_create::Message::Submit),
    );
    assert_actions!(
        told,
        [UserAction::ChannelCreate(ChannelCreateAction::Submit)]
    );
    assert!(
        effects.iter().any(|effect| matches!(
            effect,
            Effect::Api {
                req: flaxative_core::ApiRequest::CreateGuildChannel { guild_id: GUILD, request },
                ..
            } if request.r#type == ChannelType::GuildCategory && request.name == "Events"
        )),
        "{effects:?}"
    );
    // While it is out, the button is drawn but does nothing: the modal stays.
    assert!(create_modal(&app).unwrap().submitting);
}

#[test]
fn no_create_rows_without_manage_channels() {
    let app = forked(false);
    assert_eq!(row_of(&app, Target::Guild(GUILD), "Create channel"), None);
    assert_eq!(
        row_of(&app, Target::ChannelList(GUILD), "Create category"),
        None
    );
    // The channel list's menu still has its checkbox.
    assert!(row_of(&app, Target::ChannelList(GUILD), "Hide muted channels").is_some());
}

/// A right press beside the rows of the channel list opens its menu
/// (`ChannelListContextMenu.tsx`): "Hide muted channels", then "Create channel" and
/// "Create category"; a right press on a row still opens the row's.
#[test]
fn channel_list_menu_opens_from_the_empty_area() {
    let mut app = forked(true);
    let mut local = Local::default();
    // Collapse the categories so that the list ends well above the user area.
    for category in [LOBBY, Snowflake(1_554_245_919_271_026_689)] {
        user(
            &mut app,
            UserAction::ToggleCategory {
                channel_id: category,
            },
        );
    }
    // Below the last row (and in the list's top padding).
    let at = right_presses_for(&app, &local, 150.0, Target::ChannelList(GUILD))
        .last()
        .copied()
        .expect("the channel list takes a right press beside its rows");
    // On the category header it is the category's menu.
    let lobby = right_press_for(&app, &local, 150.0, Target::Category(LOBBY)).expect("Lobby");
    assert!(lobby.y + 100.0 < at.y, "{lobby:?} / {at:?}");

    let _ = tell(
        &mut local,
        &mut app,
        Message::Menus(menus::Message::Open {
            target: Target::ChannelList(GUILD),
            position: at,
        }),
    );
    let labels: Vec<String> = menus::model(&app, Target::ChannelList(GUILD))
        .flatten()
        .iter()
        .filter_map(|row| match row {
            MenuRow::Item(item) => Some(item.label.clone()),
            MenuRow::Separator => None,
        })
        .collect();
    assert_eq!(
        labels[..3],
        ["Hide muted channels", "Create channel", "Create category"]
    );
    let row = row_of(&app, Target::ChannelList(GUILD), "Create channel").unwrap();
    let (told, _) = tell(
        &mut local,
        &mut app,
        Message::Menus(menus::Message::Pick(row)),
    );
    assert_actions!(
        told,
        [UserAction::ChannelCreate(ChannelCreateAction::Open {
            guild_id: GUILD,
            parent_id: None
        })]
    );
    assert!(create_modal(&app).is_some());
}

/// The "+" at the end of a category's row opens "Create channel" under it; the rest of the
/// row still collapses the category. Without `MANAGE_CHANNELS` there is no "+".
#[test]
fn category_plus_opens_the_modal_under_it() {
    let mut app = forked(true);
    let mut local = Local::default();
    let lobby = right_press_for(&app, &local, 150.0, Target::Category(LOBBY)).expect("Lobby");
    // The row's label line: 16 px under the row's top padding.
    let along = (0u8..12)
        .map(|dy| clicks_along(&app, &local, lobby.y + f32::from(dy) * 2.0))
        .find(|clicks| {
            clicks.iter().any(|(_, messages)| {
                messages
                    .iter()
                    .any(|m| matches!(m, Message::ChannelCreate(_)))
            })
        })
        .expect("a + on Lobby's row");
    let (x, messages) = along
        .iter()
        .find(|(_, messages)| {
            messages
                .iter()
                .any(|m| matches!(m, Message::ChannelCreate(_)))
        })
        .unwrap();
    assert!(
        messages.contains(&create(channel_create::Message::Open {
            guild_id: GUILD,
            parent_id: Some(LOBBY)
        })),
        "{messages:?}"
    );
    // The "+" does not collapse the category.
    assert!(
        !messages
            .iter()
            .any(|m| matches!(m, Message::ToggleCategory(_))),
        "{messages:?}"
    );
    // Left of it, the row collapses the category as before.
    let left = along
        .iter()
        .find(|(at, _)| *at < x - 40.0)
        .map(|(_, messages)| messages.clone())
        .unwrap();
    assert!(left.contains(&Message::ToggleCategory(LOBBY)), "{left:?}");

    let (told, _) = tell(
        &mut local,
        &mut app,
        create(channel_create::Message::Open {
            guild_id: GUILD,
            parent_id: Some(LOBBY),
        }),
    );
    assert_actions!(
        told,
        [UserAction::ChannelCreate(ChannelCreateAction::Open {
            guild_id: GUILD,
            parent_id: Some(LOBBY)
        })]
    );
    assert!(create_modal(&app).is_some());

    // Without the permission: no "+".
    let app = forked(false);
    let local = Local::default();
    let lobby = right_press_for(&app, &local, 150.0, Target::Category(LOBBY)).expect("Lobby");
    for dy in 0u8..12 {
        for (_, messages) in clicks_along(&app, &local, lobby.y + f32::from(dy) * 2.0) {
            assert!(
                !messages
                    .iter()
                    .any(|m| matches!(m, Message::ChannelCreate(_))),
                "{messages:?}"
            );
        }
    }
}

/// The modal's controls: a type, the name, the URL of a link channel, the checks and the
/// server's refusal under the name.
#[test]
fn modal_fields_and_errors() {
    let mut app = forked(true);
    let mut local = Local::default();
    let _ = tell(
        &mut local,
        &mut app,
        create(channel_create::Message::Open {
            guild_id: GUILD,
            parent_id: Some(LOBBY),
        }),
    );
    // A type row is a button that sends its type.
    let model = channel_create::model(&app).unwrap();
    let card = channel_create::card(&app, &local.media, &model);
    let mut harness = Harness::new();
    let mut frame = harness.frame(card);
    let placed = harness.placed(&mut frame);
    let (_, link) = placed
        .iter()
        .find(|(text, _)| text == "Link")
        .expect("the Link row")
        .clone();
    let clicked = harness.click(&mut frame, link.center(), mouse::Button::Left);
    assert_eq!(
        clicked,
        [channel_create::Message::Type(ChannelType::GuildLink)]
    );
    drop(frame);
    let _ = tell(
        &mut local,
        &mut app,
        create(channel_create::Message::Type(ChannelType::GuildLink)),
    );
    let texts = screen_texts(&app, &local);
    assert!(texts.iter().any(|text| text == "URL"), "{texts:?}");

    // Submitting empty: the browser's message under the name and the URL.
    let (_, effects) = tell(
        &mut local,
        &mut app,
        create(channel_create::Message::Submit),
    );
    assert!(effects.is_empty(), "{effects:?}");
    let texts = screen_texts(&app, &local);
    assert_eq!(
        texts
            .iter()
            .filter(|text| *text == "Please fill out this field.")
            .count(),
        2,
        "{texts:?}"
    );
    let _ = tell(
        &mut local,
        &mut app,
        create(channel_create::Message::Name("Docs".to_owned())),
    );
    let _ = tell(
        &mut local,
        &mut app,
        create(channel_create::Message::Url("example".to_owned())),
    );
    let _ = tell(
        &mut local,
        &mut app,
        create(channel_create::Message::Submit),
    );
    let texts = screen_texts(&app, &local);
    assert!(
        texts.iter().any(|text| text == "Please enter a URL."),
        "{texts:?}"
    );

    let _ = tell(
        &mut local,
        &mut app,
        create(channel_create::Message::Url(
            "https://example.com".to_owned(),
        )),
    );
    let (_, effects) = tell(
        &mut local,
        &mut app,
        create(channel_create::Message::Submit),
    );
    let id = effects
        .iter()
        .find_map(|effect| match effect {
            Effect::Api {
                id,
                req: flaxative_core::ApiRequest::CreateGuildChannel { .. },
            } => Some(*id),
            _ => None,
        })
        .expect("the request");
    app.apply(CoreEvent::EffectFailed {
        id,
        error: CoreError::Http {
            status: 400,
            code: Some("MAX_CATEGORY_CHANNELS".to_owned()),
            message: "You've reached the maximum of 50 category channels.".to_owned(),
        },
    });
    let texts = screen_texts(&app, &local);
    assert!(
        texts
            .iter()
            .any(|text| text == "You've reached the maximum of 50 category channels."),
        "{texts:?}"
    );
}

/// "Private channel" (#776): the switch under the fields, "Next", then "Add members or
/// roles" with its search, hint and lists; a row's click toggles its checkbox.
#[test]
fn private_switch_and_access_step() {
    let mut app = forked(true);
    let mut local = Local::default();
    let _ = tell(
        &mut local,
        &mut app,
        create(channel_create::Message::Open {
            guild_id: GUILD,
            parent_id: None,
        }),
    );
    let texts = screen_texts(&app, &local);
    assert!(
        texts.iter().any(|text| text == "Private channel"),
        "{texts:?}"
    );
    let _ = tell(
        &mut local,
        &mut app,
        create(channel_create::Message::Private(true)),
    );
    let _ = tell(
        &mut local,
        &mut app,
        create(channel_create::Message::Name("secret".to_owned())),
    );
    let texts = screen_texts(&app, &local);
    assert!(texts.iter().any(|text| text == "Next"), "{texts:?}");
    let (_, effects) = tell(
        &mut local,
        &mut app,
        create(channel_create::Message::Submit),
    );
    assert!(effects.is_empty(), "{effects:?}");
    let texts = screen_texts(&app, &local);
    for wanted in [
        "Add members or roles",
        "Only the members and roles you pick, plus admins, can view this channel.",
        "Go back",
        "Skip",
    ] {
        assert!(
            texts.iter().any(|text| text == wanted),
            "{wanted}: {texts:?}"
        );
    }

    let model = channel_create::model(&app).unwrap();
    let access = model.access.clone().expect("the access step");
    let first = access
        .roles
        .first()
        .or(access.members.first())
        .expect("someone to pick")
        .clone();
    let card = channel_create::card(&app, &local.media, &model);
    let mut harness = Harness::new();
    let mut frame = harness.frame(card);
    let placed = harness.placed(&mut frame);
    let (_, row) = placed
        .iter()
        .find(|(text, _)| *text == first.name)
        .expect("the row")
        .clone();
    let clicked = harness.click(&mut frame, row.center(), mouse::Button::Left);
    assert_eq!(
        clicked,
        [channel_create::Message::ToggleAccess(first.target, true)]
    );
}
