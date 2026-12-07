//! The channel, category and guild context menus (Daily use 29, spec §3.2 (a)–(d)): a right
//! press on a channel row, a category header, a guild icon or the guild header opens its
//! menu at the cursor; the store's `MenuModel` becomes the widget's rows in order, with a
//! separator between groups; the mute row mutes until turned back on when clicked and opens
//! its durations when hovered; the copy rows show the original's toasts; a click outside
//! closes. The store is the `dailyuse` scenario's READY; the widgets run through iced's
//! widget protocol with the software renderer.

use flaxative_core::event::{IdKind, MuteDuration, MuteTarget};
use flaxative_core::menus::{MenuRow, category, channel, guild};
use flaxative_core::{ApiResult, App, CoreConfig, CoreEvent, UserAction};
use flaxative_ui::Local;
use flaxative_ui::screens::main::menus::{self, Target};
use flaxative_ui::screens::main::{self, Message, call};
use flaxative_ui::widgets::context_menu::Item;
use fluxer_proto::Snowflake;
use fluxer_proto::stream::StreamKey;
use iced::widget::space;
use iced::{Event, Point, mouse};
use secrecy::SecretString;
use serde_json::{Value, json};
use url::Url;

mod common;
mod headless;
use common::{GENERAL, GUILD, LOGIN_OK, WELL_KNOWN, dispatch, user};
use headless::Harness;

const DAILYUSE_READY: &str = include_str!("../../../fixtures/gateway/dailyuse_ready.json");
/// The category "Lobby" of "Forked".
const LOBBY: Snowflake = Snowflake(1_554_245_919_271_026_688);
/// The voice channel "Hangout" of the `dailyuse` READY.
const HANGOUT: Snowflake = Snowflake(1_554_245_923_565_993_994);
/// Where the menus open in the tests that do not look for a row.
const AT: Point = Point::new(300.0, 120.0);

/// Logged in to the `dailyuse` scenario's READY, in #general of "Forked".
fn dailyuse_app() -> App {
    let mut app = App::new(CoreConfig::new(
        Url::parse("https://fluxer.example/").expect("instance URL"),
    ));
    user(
        &mut app,
        UserAction::SubmitLogin {
            login: "demo".to_owned(),
            password: SecretString::from("demo"),
        },
    );
    app.apply(CoreEvent::Api(ApiResult::Discover(
        serde_json::from_str(WELL_KNOWN).expect("well_known fixture"),
    )));
    app.apply(CoreEvent::Api(ApiResult::Login(
        serde_json::from_str(LOGIN_OK).expect("login_ok fixture"),
    )));
    let mut ready: Value = serde_json::from_str(DAILYUSE_READY).expect("dailyuse READY");
    ready["t"] = json!("READY");
    app.apply(CoreEvent::Gateway(dispatch(&ready.to_string())));
    user(&mut app, UserAction::SelectGuild(Some(GUILD)));
    user(&mut app, UserAction::SelectChannel(GENERAL));
    app
}

/// `local` with the menu of `target` open at [`AT`].
fn open(local: &mut Local, app: &App, target: Target) {
    let told = main::update(
        local,
        Message::Menus(menus::Message::Open {
            target,
            position: AT,
        }),
        app,
    );
    assert!(told.is_empty());
}

/// The labels of the rows the store builds, "—" for a separator.
fn model_labels(model: &flaxative_core::menus::MenuModel) -> Vec<String> {
    model
        .flatten()
        .iter()
        .map(|row| match row {
            MenuRow::Item(item) => item.label.clone(),
            MenuRow::Separator => "—".to_owned(),
        })
        .collect()
}

/// The labels of the widget's rows, "—" for a separator.
fn item_labels(items: &[Item<'_, Message>]) -> Vec<String> {
    items
        .iter()
        .map(|item| match item {
            Item::Action { label, .. }
            | Item::Toggle { label, .. }
            | Item::Check { label, .. }
            | Item::Submenu { label, .. }
            | Item::HintedSubmenu { label, .. } => label.clone(),
            Item::Custom { .. } | Item::Wide { .. } => "custom".to_owned(),
            Item::Separator => "—".to_owned(),
        })
        .collect()
}

/// The index among the drawn rows of the row labelled `label`.
fn row_of(app: &App, target: Target, label: &str) -> usize {
    model_labels(&menus::model(app, target))
        .iter()
        .position(|row| row == label)
        .unwrap_or_else(|| panic!("no row {label:?}"))
}

/// Right presses down the column at `x` of the main screen; the first menu each one opens.
fn right_presses(app: &App, local: &Local, x: f32) -> Vec<(Target, Point)> {
    let model = main::model(app);
    let mut harness = Harness::new();
    let mut frame = harness.frame(main::view(&model, &main::RailModel::solo(app), local, app));
    let mut opened = Vec::new();
    for y in (0u16..600).step_by(3) {
        let at = Point::new(x, f32::from(y));
        let published = harness.event(
            &mut frame,
            at,
            &Event::Mouse(mouse::Event::ButtonPressed(mouse::Button::Right)),
        );
        for message in published {
            if let Message::Menus(menus::Message::Open { target, position }) = message {
                assert_eq!(position, at, "the menu opens where the cursor is");
                if !opened.iter().any(|(seen, _)| *seen == target) {
                    opened.push((target, position));
                }
            }
        }
    }
    opened
}

#[test]
fn right_press_opens_menu_at_cursor() {
    let app = dailyuse_app();
    let mut local = Local::default();

    // The sidebar: the guild header, the category headers and the channel rows.
    let sidebar = right_presses(&app, &local, 160.0);
    let targets: Vec<Target> = sidebar.iter().map(|(target, _)| *target).collect();
    assert_eq!(targets.first(), Some(&Target::Guild(GUILD)), "{targets:?}");
    assert!(targets.contains(&Target::Category(LOBBY)), "{targets:?}");
    assert!(targets.contains(&Target::Channel(GENERAL)), "{targets:?}");
    assert!(targets.contains(&Target::Channel(HANGOUT)), "{targets:?}");

    // The guild rail: the guild icon (not the DM button).
    let rail = right_presses(&app, &local, 36.0);
    let targets: Vec<Target> = rail.iter().map(|(target, _)| *target).collect();
    assert!(targets.contains(&Target::Guild(GUILD)), "{targets:?}");
    assert!(
        targets
            .iter()
            .all(|target| matches!(target, Target::Guild(_))),
        "{targets:?}"
    );

    // Opening #general's menu at the cursor: the state keeps where, the screen draws it.
    let (target, position) = *sidebar
        .iter()
        .find(|(target, _)| *target == Target::Channel(GENERAL))
        .expect("#general's row");
    let told = main::update(
        &mut local,
        Message::Menus(menus::Message::Open { target, position }),
        &app,
    );
    assert!(told.is_empty());
    let open = local.account.menus.open.as_ref().expect("an open menu");
    assert_eq!(open.target, Target::Channel(GENERAL));
    assert_eq!(open.position, position);
    assert_eq!(open.submenu, None);

    let model = main::model(&app);
    let mut harness = Harness::new();
    let mut frame = harness.frame(main::view(
        &model,
        &main::RailModel::solo(&app),
        &local,
        &app,
    ));
    let texts = harness.texts(&mut frame);
    for label in [
        "Copy channel link",
        "Notification settings",
        "Copy channel ID",
    ] {
        assert!(texts.iter().any(|text| text == label), "{label}: {texts:?}");
    }
}

/// The whole guild header opens the guild menu, the banner under the name included
/// (`GuildHeader.tsx`: `onContextMenu` on `.headerContainer`, as high as the banner; #1321).
#[test]
fn right_press_anywhere_on_the_banner_header_opens_the_guild_menu() {
    let app = dailyuse_app();
    let mut local = Local::default();
    common::load_fixture_images(&app, &mut local);
    let model = main::model(&app);
    assert!(model.sidebar.banner.is_some(), "the guild has a banner");
    let banner_height = (f32::from(model.sidebar.width) * 9.0 / 16.0)
        .max(flaxative_ui::theme::DARK.layout.header_height);
    let mut harness = Harness::new();
    let mut frame = harness.frame(main::view(
        &model,
        &main::RailModel::solo(&app),
        &local,
        &app,
    ));
    let name = harness
        .placed_texts(&mut frame)
        .into_iter()
        .find(|(text, _)| text == "Forked")
        .expect("the guild's name is drawn")
        .1;
    let right = Event::Mouse(mouse::Event::ButtonPressed(mouse::Button::Right));
    // The name is centred in the header's row (its height less the 1 px border), which lies
    // over the banner's top.
    let banner_top = name.center_y() - (flaxative_ui::theme::DARK.layout.header_height - 1.0) / 2.0;
    // Below the name, down to the banner's last row, and beside it.
    let mut points: Vec<Point> = (0u16..)
        .map(|step| name.y + name.height + 4.0 + f32::from(step) * 8.0)
        .take_while(|y| *y < banner_top + banner_height - 2.0)
        .map(|y| Point::new(name.x + 4.0, y))
        .collect();
    points.push(Point::new(name.x + name.width + 20.0, name.center_y()));
    assert!(points.len() > 3, "the banner reaches below the name");
    for at in points {
        let published = harness.event(&mut frame, at, &right);
        assert!(
            published.iter().any(|message| matches!(
                message,
                Message::Menus(menus::Message::Open {
                    target: Target::Guild(GUILD),
                    ..
                })
            )),
            "a right press at {at:?} opens the guild menu: {published:?}"
        );
    }
}

#[test]
fn model_to_items_preserves_order_and_separators() {
    let app = dailyuse_app();
    for (target, built) in [
        (Target::Channel(GENERAL), channel(&app, GENERAL)),
        (Target::Channel(HANGOUT), channel(&app, HANGOUT)),
        (Target::Category(LOBBY), category(&app, LOBBY)),
        (Target::Guild(GUILD), guild(&app, GUILD)),
    ] {
        let model = menus::model(&app, target);
        assert_eq!(model_labels(&model), model_labels(&built), "{target:?}");
        let items = menus::items(&model, Message::Menus);
        assert_eq!(item_labels(&items), model_labels(&model), "{target:?}");
        assert!(!matches!(items.first(), Some(Item::Separator)));
        assert!(!matches!(items.last(), Some(Item::Separator)));
    }

    // The kinds carry over: the mute row is a submenu whose own click acts, the category's
    // "Mark as read" with nothing unread is disabled, "Hide muted channels" a checkbox,
    // "Leave community" a danger row.
    let items = menus::items(
        &menus::model(&app, Target::Channel(GENERAL)),
        Message::Menus,
    );
    let mute = &items[row_of(&app, Target::Channel(GENERAL), "Mute channel")];
    let Item::Submenu {
        items: durations,
        on_press,
        ..
    } = mute
    else {
        panic!("the mute row is a submenu");
    };
    assert_eq!(durations.len(), 9);
    assert!(on_press.is_some());

    let items = menus::items(&menus::model(&app, Target::Guild(GUILD)), Message::Menus);
    let hide = &items[row_of(&app, Target::Guild(GUILD), "Hide muted channels")];
    assert!(matches!(hide, Item::Toggle { .. }));
    if let Some(leave) = model_labels(&menus::model(&app, Target::Guild(GUILD)))
        .iter()
        .position(|label| label == "Leave community")
    {
        assert!(matches!(items[leave], Item::Action { danger: true, .. }));
    }
}

#[test]
fn disabled_category_mark_read_does_nothing() {
    let mut app = dailyuse_app();
    // Lobby has unread messages; once read, its "Mark as read" stays, disabled.
    user(&mut app, UserAction::MarkCategoryRead(LOBBY));
    let model = menus::model(&app, Target::Category(LOBBY));
    let index = row_of(&app, Target::Category(LOBBY), "Mark as read");
    assert!(
        matches!(
            model.flatten()[index],
            MenuRow::Item(flaxative_core::menus::MenuItem {
                kind: flaxative_core::menus::MenuItemKind::Disabled,
                ..
            })
        ),
        "a read category's \"Mark as read\" is disabled"
    );
    let items = menus::items(&model, Message::Menus);
    assert!(matches!(items[index], Item::Action { disabled: true, .. }));
    let mut local = Local::default();
    open(&mut local, &app, Target::Category(LOBBY));
    let told = main::update(
        &mut local,
        Message::Menus(menus::Message::Pick(index)),
        &app,
    );
    assert!(told.is_empty());
}

#[test]
fn guild_mark_read_stays_while_the_menu_is_open() {
    // `GuildContextMenu.tsx`: `preserveInitialMarkAsReadVisibility: true`.
    let mut app = dailyuse_app();
    let target = Target::Guild(GUILD);
    let index = row_of(&app, target, "Mark as read");
    let mut local = Local::default();
    open(&mut local, &app, target);

    // The guild becomes read while the menu is open: the row stays, and still acts.
    user(&mut app, UserAction::MarkGuildRead(GUILD));
    assert!(
        !model_labels(&menus::model(&app, target)).contains(&"Mark as read".to_owned()),
        "a read guild's new menu has no \"Mark as read\""
    );
    let open_menu = local.account.menus.open.as_ref().expect("an open menu");
    let labels = model_labels(&menus::open_model(&app, open_menu));
    assert_eq!(labels[index], "Mark as read", "{labels:?}");
    let told = main::update(
        &mut local,
        Message::Menus(menus::Message::Pick(index)),
        &app,
    );
    assert!(
        matches!(told.as_slice(), [UserAction::MarkGuildRead(id)] if *id == GUILD),
        "{told:?}"
    );

    // A menu opened on the read guild has none.
    open(&mut local, &app, target);
    let open_menu = local.account.menus.open.as_ref().expect("an open menu");
    assert!(
        !model_labels(&menus::open_model(&app, open_menu)).contains(&"Mark as read".to_owned())
    );
}

#[test]
fn stream_menu_closes_the_channel_menu() {
    let app = dailyuse_app();
    let mut local = Local::default();
    open(&mut local, &app, Target::Channel(GENERAL));
    main::update(
        &mut local,
        Message::Call(call::Message::OpenStreamMenu {
            key: StreamKey::new(Some(GUILD), Some(HANGOUT), "connection"),
            position: AT,
        }),
        &app,
    );
    assert!(local.stream_menu.is_some());
    assert!(local.account.menus.open.is_none());
}

#[test]
fn mute_submenu_click_parent_mutes_forever() {
    let app = dailyuse_app();
    let target = Target::Channel(GENERAL);
    let mute = row_of(&app, target, "Mute channel");

    // A click on the row itself, in the drawn menu, picks it.
    let mut local = Local::default();
    open(&mut local, &app, target);
    let mut harness = Harness::new();
    let mut picked = Vec::new();
    for y in (AT.y as u16..AT.y as u16 + 400).step_by(4) {
        let mut frame = harness.frame(menus::over(space().into(), &local.account.menus, &app, 0));
        let at = Point::new(AT.x + 40.0, f32::from(y));
        for message in harness.click(&mut frame, at, mouse::Button::Left) {
            if let Message::Menus(menus::Message::Pick(row)) = message {
                picked.push(row);
            }
        }
    }
    assert!(picked.contains(&mute), "{picked:?}");

    // Picking it mutes until turned back on and closes the menu.
    let told = main::update(&mut local, Message::Menus(menus::Message::Pick(mute)), &app);
    assert!(
        matches!(
            told.as_slice(),
            [UserAction::Mute(MuteTarget::Channel(id), MuteDuration::Forever)] if *id == GENERAL
        ),
        "{told:?}"
    );
    assert!(local.account.menus.open.is_none());

    // Hovering opens the durations; the first one mutes for 15 minutes.
    open(&mut local, &app, target);
    main::update(
        &mut local,
        Message::Menus(menus::Message::Submenu(Some(mute))),
        &app,
    );
    assert_eq!(
        local
            .account
            .menus
            .open
            .as_ref()
            .and_then(|open| open.submenu),
        Some(mute)
    );
    {
        let model = main::model(&app);
        let mut frame = harness.frame(main::view(
            &model,
            &main::RailModel::solo(&app),
            &local,
            &app,
        ));
        let texts = harness.texts(&mut frame);
        for label in ["For 15 minutes", "For 24 hours", "Until I turn it back on"] {
            assert!(texts.iter().any(|text| text == label), "{label}: {texts:?}");
        }
    }
    let told = main::update(
        &mut local,
        Message::Menus(menus::Message::PickSub { row: mute, item: 0 }),
        &app,
    );
    assert!(
        matches!(
            told.as_slice(),
            [UserAction::Mute(MuteTarget::Channel(id), MuteDuration::Minutes(15))] if *id == GENERAL
        ),
        "{told:?}"
    );
    assert!(local.account.menus.open.is_none());
}

#[test]
fn voice_row_open_chat() {
    let app = dailyuse_app();
    let target = Target::Channel(HANGOUT);
    assert_eq!(row_of(&app, target, "Open chat"), 0);
    let mut local = Local::default();
    open(&mut local, &app, target);
    let told = main::update(&mut local, Message::Menus(menus::Message::Pick(0)), &app);
    assert!(
        matches!(told.as_slice(), [UserAction::SelectChannel(id)] if *id == HANGOUT),
        "{told:?}"
    );
    assert!(local.account.menus.open.is_none());
}

#[test]
fn copy_rows_show_their_toast() {
    let app = dailyuse_app();
    let cases = [
        (
            Target::Channel(GENERAL),
            "Copy channel ID",
            "Channel ID copied",
        ),
        (
            Target::Channel(GENERAL),
            "Copy channel link",
            "Channel link copied",
        ),
        (
            Target::Category(LOBBY),
            "Copy category ID",
            "Category ID copied",
        ),
        (
            Target::Guild(GUILD),
            "Copy community ID",
            "Copied to clipboard",
        ),
    ];
    for (target, label, toast) in cases {
        let mut local = Local::default();
        local.account.messages.now_unix = 1_000;
        open(&mut local, &app, target);
        let row = row_of(&app, target, label);
        let told = main::update(&mut local, Message::Menus(menus::Message::Pick(row)), &app);
        assert_eq!(told.len(), 1, "{label}");
        assert!(
            matches!(
                told[0],
                UserAction::CopyId(IdKind::Channel | IdKind::Category | IdKind::Guild, _)
                    | UserAction::CopyChannelLink(_)
            ),
            "{told:?}"
        );
        // The copy publishes a snapshot, which starts the toast's clock.
        local.account.menus.sync(1_000);
        assert_eq!(local.account.menus.toast(1_000), Some(toast), "{label}");
        assert_eq!(local.account.menus.toast(1_002), Some(toast), "{label}");
        assert_eq!(local.account.menus.toast(1_003), None, "{label}");
    }
}

#[test]
fn copy_toast_starts_with_the_next_snapshot() {
    // The screen's clock is the last snapshot's: in a quiet session it is long past.
    let app = dailyuse_app();
    let target = Target::Channel(GENERAL);
    let mut local = Local::default();
    local.account.messages.now_unix = 1_000;
    open(&mut local, &app, target);
    let row = row_of(&app, target, "Copy channel ID");
    main::update(&mut local, Message::Menus(menus::Message::Pick(row)), &app);
    assert_eq!(local.account.menus.toast(1_000), Some("Channel ID copied"));

    // The copy's snapshot arrives at the real time: the toast shows for 3 s from then.
    local.account.menus.sync(5_000);
    assert_eq!(local.account.menus.toast(5_000), Some("Channel ID copied"));
    assert_eq!(local.account.menus.toast(5_002), Some("Channel ID copied"));
    assert_eq!(local.account.menus.toast_until(), Some(5_003));
    assert_eq!(local.account.menus.toast(5_003), None);

    // A later snapshot does not restart it; once it is over the timer stops.
    local.account.menus.sync(5_001);
    assert_eq!(local.account.menus.toast_until(), Some(5_003));
    local.account.menus.sync(5_003);
    assert_eq!(local.account.menus.toast_until(), None);
    assert_eq!(local.account.menus.toast(5_003), None);
}

#[test]
fn outside_click_closes() {
    let app = dailyuse_app();
    let mut local = Local::default();
    open(&mut local, &app, Target::Guild(GUILD));
    let mut harness = Harness::new();
    let mut frame = harness.frame(menus::over(space().into(), &local.account.menus, &app, 0));
    let published = harness.click(&mut frame, Point::new(850.0, 560.0), mouse::Button::Left);
    assert_eq!(published, [Message::Menus(menus::Message::Close)]);
    let told = main::update(&mut local, Message::Menus(menus::Message::Close), &app);
    assert!(told.is_empty());
    assert!(local.account.menus.open.is_none());
    // Escape goes through the same door (`app.rs` closes it on the window's Escape).
    open(&mut local, &app, Target::Guild(GUILD));
    assert!(local.account.menus.close());
    assert!(!local.account.menus.close());
}

/// A message from Ada in `channel`, newer than anything in the fixtures.
fn new_message(app: &mut App, channel: Snowflake) {
    let mut message: Value = serde_json::to_value(common::message(
        1_554_300_000_000_000_000,
        common::ADA,
        "2026-11-14T10:00:00Z",
        "news",
    ))
    .expect("a message");
    message["channel_id"] = json!(channel.to_string());
    message["guild_id"] = json!(GUILD.to_string());
    app.apply(CoreEvent::Gateway(
        fluxer_proto::GatewayEvent::from_dispatch("MESSAGE_CREATE", message)
            .expect("MESSAGE_CREATE"),
    ));
}

/// A text channel of "Forked" other than #general that has a "Mark as read" row.
fn unread_channel(app: &App) -> Snowflake {
    let mut ids: Vec<Snowflake> = app.channels.by_id.keys().copied().collect();
    ids.sort();
    ids.into_iter()
        .find(|id| {
            *id != GENERAL
                && model_labels(&menus::model(app, Target::Channel(*id)))
                    .contains(&"Mark as read".to_owned())
        })
        .expect("an unread channel in the dailyuse READY")
}

/// Picks the row labelled `label` of the menu as it was drawn when it opened.
fn pick_drawn(local: &mut Local, app: &App, drawn: &[String], label: &str) -> Vec<UserAction> {
    let index = drawn
        .iter()
        .position(|row| row == label)
        .unwrap_or_else(|| panic!("no row {label:?} in {drawn:?}"));
    main::update(local, Message::Menus(menus::Message::Pick(index)), app)
}

#[test]
fn channel_mark_read_stays_while_the_menu_is_open() {
    // `ChannelContextMenu.tsx`: `preserveInitialMarkAsReadVisibility` (`ChannelMenuData.tsx:217-218`).
    let mut app = dailyuse_app();
    let channel = unread_channel(&app);
    let target = Target::Channel(channel);
    let mut local = Local::default();
    open(&mut local, &app, target);
    let drawn = model_labels(&menus::model(&app, target));

    // The channel becomes read under the open menu: its rows do not move.
    user(&mut app, UserAction::MarkRead(channel));
    assert!(!model_labels(&menus::model(&app, target)).contains(&"Mark as read".to_owned()));
    let open_menu = local.account.menus.open.as_ref().expect("an open menu");
    assert_eq!(model_labels(&menus::open_model(&app, open_menu)), drawn);
    let told = pick_drawn(&mut local, &app, &drawn, "Notification settings");
    assert!(
        matches!(told.as_slice(), [UserAction::OpenNotificationSettings { guild_id }] if *guild_id == GUILD),
        "{told:?}"
    );

    // And its "Mark as read" still acts.
    let mut app = dailyuse_app();
    open(&mut local, &app, target);
    user(&mut app, UserAction::MarkRead(channel));
    let told = pick_drawn(&mut local, &app, &drawn, "Mark as read");
    assert!(
        matches!(told.as_slice(), [UserAction::MarkRead(id)] if *id == channel),
        "{told:?}"
    );
}

#[test]
fn channel_read_when_opened_gains_no_mark_read() {
    let mut app = dailyuse_app();
    let channel = unread_channel(&app);
    user(&mut app, UserAction::MarkRead(channel));
    let target = Target::Channel(channel);
    let mut local = Local::default();
    open(&mut local, &app, target);
    let drawn = model_labels(&menus::model(&app, target));
    assert!(!drawn.contains(&"Mark as read".to_owned()));

    // A message arrives under the open menu: no row appears, the drawn rows act.
    new_message(&mut app, channel);
    assert!(
        model_labels(&menus::model(&app, target)).contains(&"Mark as read".to_owned()),
        "the message makes the channel unread"
    );
    let open_menu = local.account.menus.open.as_ref().expect("an open menu");
    assert_eq!(model_labels(&menus::open_model(&app, open_menu)), drawn);
    let told = pick_drawn(&mut local, &app, &drawn, "Notification settings");
    assert!(
        matches!(told.as_slice(), [UserAction::OpenNotificationSettings { guild_id }] if *guild_id == GUILD),
        "{told:?}"
    );
}

#[test]
fn guild_read_when_opened_gains_no_mark_read() {
    // `GuildMenuData.tsx:157-158`: `initialHasGuildUnread` both ways.
    let mut app = dailyuse_app();
    let channel = unread_channel(&app);
    user(&mut app, UserAction::MarkGuildRead(GUILD));
    let target = Target::Guild(GUILD);
    let mut local = Local::default();
    open(&mut local, &app, target);
    let drawn = model_labels(&menus::model(&app, target));
    assert!(!drawn.contains(&"Mark as read".to_owned()));

    new_message(&mut app, channel);
    assert!(
        model_labels(&menus::model(&app, target)).contains(&"Mark as read".to_owned()),
        "the message makes the guild unread"
    );
    let open_menu = local.account.menus.open.as_ref().expect("an open menu");
    assert_eq!(model_labels(&menus::open_model(&app, open_menu)), drawn);
}

/// Clicks the row labelled `label` of the open menu as it is drawn, and hands what it
/// published to the main screen: what the store is told.
fn click_drawn(local: &mut Local, app: &App, label: &str) -> Vec<UserAction> {
    let mut harness = Harness::new();
    let published = {
        let mut frame = harness.frame(menus::over(space().into(), &local.account.menus, app, 0));
        let at = harness
            .placed(&mut frame)
            .into_iter()
            .find(|(text, _)| text == label)
            .map(|(_, bounds)| bounds.center())
            .unwrap_or_else(|| panic!("no drawn row {label:?}"));
        harness.click(&mut frame, at, mouse::Button::Left)
    };
    assert!(
        published
            .iter()
            .any(|message| matches!(message, Message::Menus(menus::Message::Pick(_)))),
        "{published:?}"
    );
    published
        .into_iter()
        .flat_map(|message| main::update(local, message, app))
        .collect()
}

#[test]
/// "Edit community profile" on a server without member cosmetics (Community profiles 12,
/// #1092; spec §5.9): the drawn row tells the store `OpenCommunityProfile`, no sheet opens,
/// and the store opens Settings → Profile with the community as the scope.
fn the_menu_row_without_cosmetics_opens_the_page() {
    let mut app = common::cosmetics::cosmetics_app_with(false, &[]);
    let mut local = Local::default();
    open(&mut local, &app, Target::Guild(GUILD));
    let told = click_drawn(&mut local, &app, guild::EDIT_COMMUNITY_PROFILE);
    assert!(
        matches!(told.as_slice(), [UserAction::OpenCommunityProfile(id)] if *id == GUILD),
        "{told:?}"
    );
    assert!(local.account.menus.open.is_none());
    assert_eq!(local.account.community_profile.guild, None, "no sheet");
    for action in told {
        app.apply(CoreEvent::User(action));
    }
    assert_eq!(
        app.ui.settings,
        Some(flaxative_core::SettingsTab::MyProfile)
    );
    assert_eq!(
        app.profile_edit.scope,
        flaxative_core::profile_edit::community::ProfileScope::Community(GUILD)
    );
}

#[test]
/// "Edit community profile" on a server with member cosmetics: the drawn row opens the
/// sheet (which leads to the page with its own button) and the page does not open.
fn with_cosmetics_opens_the_sheet() {
    use flaxative_ui::screens::main::modals::community_profile;
    let mut app = common::cosmetics::cosmetics_app(&[]);
    let mut local = Local::default();
    open(&mut local, &app, Target::Guild(GUILD));
    let told = click_drawn(&mut local, &app, guild::EDIT_COMMUNITY_PROFILE);
    assert!(
        matches!(told.as_slice(), [UserAction::OpenCosmeticsPicker(id)] if *id == GUILD),
        "{told:?}"
    );
    assert!(local.account.menus.open.is_none());
    for action in told {
        app.apply(CoreEvent::User(action));
    }
    assert_eq!(
        community_profile::model(&app, &local.account.community_profile),
        Some(GUILD),
        "the sheet shows"
    );
    assert_eq!(
        app.ui.settings, None,
        "the page waits for the sheet's button"
    );
}
