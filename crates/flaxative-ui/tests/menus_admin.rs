//! The administration rows of the menus (Server administration 27; spec §3.1 rows 36,
//! 59–68): the channel, category, guild and member menus draw the store's rows in its order
//! with the original's icons; "Roles ▸" is a list of checkboxes with each role's colour that
//! stays open while roles are ticked (#640); "Community settings ▸" lists the tabs; Shift on
//! "Duplicate channel" copies at once. Over the devserver `serveradmin` scenario's READY
//! (`fixtures/gateway/serveradmin_ready.json`: the user owns "Forked") and its moderator
//! variant.

use flaxative_core::admin::{AdminAction, ChannelAdminAction, MemberAction, perms};
use flaxative_core::menus::{MenuRow, UserMenuContext};
use flaxative_core::{ApiResult, App, CoreConfig, CoreEvent, UserAction};
use flaxative_ui::Local;
use flaxative_ui::screens::main::menus::{self, Target};
use flaxative_ui::screens::main::{self, Message};
use flaxative_ui::theme::icons::IconName;
use flaxative_ui::widgets::context_menu::Item;
use fluxer_proto::Snowflake;
use iced::Point;
use secrecy::SecretString;
use url::Url;

mod common;
use common::{GENERAL, GUILD, LOGIN_OK, WELL_KNOWN, dispatch};

const READY: &str = include_str!("../../../fixtures/gateway/serveradmin_ready.json");
const MODERATOR_READY: &str =
    include_str!("../../../fixtures/gateway/serveradmin_moderator_ready.json");
/// mallory: a member of "Forked" with the Members role.
const MALLORY: Snowflake = Snowflake(1_554_240_000_000_000_006);
/// The category "Lobby".
const LOBBY: Snowflake = Snowflake(1_554_245_919_271_026_688);
const HELPERS: Snowflake = Snowflake(1_554_245_932_155_928_580);
const AT: Point = Point::new(300.0, 120.0);

fn logged_in(ready: &str) -> App {
    let mut app = App::new(CoreConfig::new(
        Url::parse("https://fluxer.example/").expect("instance URL"),
    ));
    app.apply(CoreEvent::User(UserAction::SubmitLogin {
        login: "demo".to_owned(),
        password: SecretString::from("demo"),
    }));
    app.apply(CoreEvent::Api(ApiResult::Discover(
        serde_json::from_str(WELL_KNOWN).expect("well_known fixture"),
    )));
    app.apply(CoreEvent::Api(ApiResult::Login(
        serde_json::from_str(LOGIN_OK).expect("login_ok fixture"),
    )));
    app.apply(CoreEvent::Gateway(dispatch(ready)));
    app.apply(CoreEvent::User(UserAction::SelectGuild(Some(GUILD))));
    app.apply(CoreEvent::User(UserAction::SelectChannel(GENERAL)));
    app
}

fn member(user_id: Snowflake) -> Target {
    Target::User(UserMenuContext {
        user_id,
        guild_id: Some(GUILD),
        channel_id: Some(GENERAL),
        message: None,
    })
}

fn labels(items: &[Item<'_, Message>]) -> Vec<String> {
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

fn index_of(items: &[Item<'_, Message>], label: &str) -> usize {
    labels(items)
        .iter()
        .position(|row| row == label)
        .unwrap_or_else(|| panic!("no row {label:?} in {:?}", labels(items)))
}

/// The icon and the danger look of the action row `label`.
fn action_look(items: &[Item<'_, Message>], label: &str) -> (Option<IconName>, bool) {
    match &items[index_of(items, label)] {
        Item::Action { icon, danger, .. } => (*icon, *danger),
        _ => panic!("{label:?} is not an action row"),
    }
}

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

/// Every menu draws the store's rows in its order, the administration rows with the
/// original's icons (`ContextMenuIcons.tsx`) and danger look.
#[test]
fn menu_rows_drawn_in_core_order() {
    let app = logged_in(READY);
    for target in [
        member(MALLORY),
        Target::Channel(GENERAL),
        Target::Category(LOBBY),
        Target::Guild(GUILD),
    ] {
        let model = menus::model(&app, target);
        let items = menus::items(&model, Message::Menus);
        assert_eq!(labels(&items), model_labels(&model), "{target:?}");
    }

    let items = menus::items(&menus::model(&app, member(MALLORY)), Message::Menus);
    assert_eq!(
        action_look(&items, "Change nickname"),
        (Some(IconName::PencilSimple), false)
    );
    assert_eq!(
        action_look(&items, "Transfer ownership"),
        (Some(IconName::Crown), true)
    );
    assert_eq!(
        action_look(&items, "Timeout"),
        (Some(IconName::Clock), true)
    );
    assert_eq!(
        action_look(&items, "Kick member"),
        (Some(IconName::Boot), true)
    );
    assert_eq!(
        action_look(&items, "Ban member"),
        (Some(IconName::Gavel), true)
    );
    // The moderation group in `GuildMemberContextMenu.tsx`'s order, before "Roles ▸".
    let all = labels(&items);
    let at = |label: &str| index_of(&items, label);
    assert!(at("Transfer ownership") < at("Timeout"));
    assert!(at("Timeout") < at("Kick member"));
    assert!(at("Kick member") < at("Ban member"));
    assert!(at("Ban member") < at("Roles"), "{all:?}");

    let items = menus::items(
        &menus::model(&app, Target::Channel(GENERAL)),
        Message::Menus,
    );
    assert_eq!(
        action_look(&items, "Edit channel"),
        (Some(IconName::Gear), false)
    );
    assert_eq!(
        action_look(&items, "Duplicate channel"),
        (Some(IconName::CopySimple), false)
    );
    assert_eq!(
        action_look(&items, "Delete channel"),
        (Some(IconName::Trash), true)
    );
    let items = menus::items(&menus::model(&app, Target::Category(LOBBY)), Message::Menus);
    assert_eq!(
        action_look(&items, "Edit category"),
        (Some(IconName::Gear), false)
    );
    assert_eq!(
        action_look(&items, "Delete category"),
        (Some(IconName::Trash), true)
    );
}

/// "Roles ▸" with MANAGE_ROLES: every role but @everyone as a checkbox with its colour dot
/// (`int2rgb(0)` for a role without one); a click sends the toggle at once and leaves the
/// menu and the submenu open (`closeOnChange={false}`). A role the user may not manage is
/// faded and does nothing.
#[test]
fn roles_submenu_checkbox_emits_toggle_and_stays_open() {
    let app = logged_in(READY);
    let mut local = Local::default();
    open(&mut local, &app, member(MALLORY));
    let model = menus::model(&app, member(MALLORY));
    let items = menus::items_in(&app, Some(GUILD), &model, Message::Menus);
    let row = index_of(&items, "Roles");
    let Item::Submenu { items: roles, .. } = &items[row] else {
        panic!("Roles is a submenu");
    };
    let checks: Vec<(String, bool, bool, Option<iced::Color>)> = roles
        .iter()
        .map(|item| match item {
            Item::Check {
                label,
                checked,
                disabled,
                swatch,
                ..
            } => (label.clone(), *checked, *disabled, *swatch),
            _ => panic!("a role row is a checkbox"),
        })
        .collect();
    assert_eq!(
        checks,
        vec![
            (
                "Admins".to_owned(),
                false,
                false,
                Some(menus::role_color(15_158_332))
            ),
            (
                "Moderators".to_owned(),
                false,
                false,
                Some(menus::role_color(15_105_570))
            ),
            (
                "Helpers".to_owned(),
                false,
                false,
                Some(menus::role_color(3_066_993))
            ),
            (
                "Members".to_owned(),
                true,
                false,
                Some(menus::NO_ROLE_COLOR)
            ),
        ]
    );
    assert_eq!(menus::NO_ROLE_COLOR, iced::Color::from_rgb8(219, 222, 225));

    let told = main::update(
        &mut local,
        Message::Menus(menus::Message::Submenu(Some(row))),
        &app,
    );
    assert!(told.is_empty());
    let helpers = checks
        .iter()
        .position(|(label, ..)| label == "Helpers")
        .expect("Helpers");
    let told = main::update(
        &mut local,
        Message::Menus(menus::Message::PickSub { row, item: helpers }),
        &app,
    );
    assert!(
        matches!(
            told.as_slice(),
            [UserAction::Admin(AdminAction::Member(
                MemberAction::ToggleRole {
                    guild_id: GUILD,
                    user_id: MALLORY,
                    role_id: HELPERS,
                }
            ))]
        ),
        "{told:?}"
    );
    let still = local
        .account
        .menus
        .open
        .as_ref()
        .expect("the menu stays open");
    assert_eq!(still.submenu, Some(row));

    // Ticked again from the store's answer: the box shows the change at once.
    let mut app = app;
    for action in told {
        app.apply(CoreEvent::User(action));
    }
    let model = menus::model(&app, member(MALLORY));
    let items = menus::items_in(&app, Some(GUILD), &model, Message::Menus);
    let Item::Submenu { items: roles, .. } = &items[row] else {
        panic!("Roles is a submenu");
    };
    assert!(matches!(&roles[helpers], Item::Check { checked: true, .. }));

    // The moderator manages neither Admins nor their own Moderators: faded, inert.
    let app = logged_in(MODERATOR_READY);
    assert!(perms::moderation_caps(&app, GUILD, MALLORY).roles);
    {
        let mut local = Local::default();
        open(&mut local, &app, member(MALLORY));
        let model = menus::model(&app, member(MALLORY));
        let items = menus::items_in(&app, Some(GUILD), &model, Message::Menus);
        let row = index_of(&items, "Roles");
        let Item::Submenu { items: roles, .. } = &items[row] else {
            panic!("Roles is a submenu");
        };
        let admins = labels(roles)
            .iter()
            .position(|label| label == "Admins")
            .expect("Admins");
        assert!(matches!(&roles[admins], Item::Check { disabled: true, .. }));
        let told = main::update(
            &mut local,
            Message::Menus(menus::Message::PickSub { row, item: admins }),
            &app,
        );
        assert!(told.is_empty());
    }
}

/// "Community settings ▸": a row per tab the user may open, by its label; a row opens the
/// settings on its tab, the trigger on the first.
#[test]
fn settings_submenu_rows() {
    let app = logged_in(READY);
    let tabs = perms::settings_tabs(&app, GUILD);
    assert!(!tabs.is_empty());
    let mut local = Local::default();
    open(&mut local, &app, Target::Guild(GUILD));
    let items = menus::items(&menus::model(&app, Target::Guild(GUILD)), Message::Menus);
    let row = index_of(&items, "Community settings");
    let Item::Submenu {
        items: rows,
        on_press,
        ..
    } = &items[row]
    else {
        panic!("Community settings is a submenu");
    };
    assert!(on_press.is_some());
    assert_eq!(
        labels(rows),
        tabs.iter()
            .map(|tab| tab.label().to_owned())
            .collect::<Vec<_>>()
    );
    let told = main::update(
        &mut local,
        Message::Menus(menus::Message::PickSub { row, item: 1 }),
        &app,
    );
    assert!(
        matches!(
            told.as_slice(),
            [UserAction::Admin(AdminAction::OpenGuildSettings { guild_id: GUILD, tab: Some(tab) })]
                if *tab == tabs[1]
        ),
        "{told:?}"
    );
    assert!(local.account.menus.open.is_none());

    open(&mut local, &app, Target::Guild(GUILD));
    let told = main::update(&mut local, Message::Menus(menus::Message::Pick(row)), &app);
    assert!(matches!(
        told.as_slice(),
        [UserAction::Admin(AdminAction::OpenGuildSettings {
            guild_id: GUILD,
            tab: None
        })]
    ));
}

/// "Duplicate channel" opens its modal; with Shift held it copies the channel at once
/// under its own name (`event.shiftKey`).
#[test]
fn shift_duplicate_flag() {
    let app = logged_in(READY);
    let row = {
        let items = menus::items(
            &menus::model(&app, Target::Channel(GENERAL)),
            Message::Menus,
        );
        index_of(&items, "Duplicate channel")
    };
    for shift in [false, true] {
        let mut state = menus::State::default();
        menus::update(
            &mut state,
            menus::Message::Open {
                target: Target::Channel(GENERAL),
                position: AT,
            },
            &app,
            shift,
        );
        let told = menus::update(&mut state, menus::Message::Pick(row), &app, shift);
        let expected = if shift {
            ChannelAdminAction::Duplicate {
                channel_id: GENERAL,
                name: "general".to_owned(),
            }
        } else {
            ChannelAdminAction::OpenDuplicate {
                channel_id: GENERAL,
            }
        };
        assert!(
            matches!(
                told.as_slice(),
                [UserAction::Admin(AdminAction::Channel(action))] if *action == expected
            ),
            "{told:?}"
        );
    }
}
