//! Community settings → Roles (Server administration 25; `GT/GuildRolesTab.tsx`,
//! `GT/guild_roles_tab/{RoleSidebar,RoleItem,RoleEditor}.tsx`, `AM/RoleContextMenu.tsx`),
//! without a window, over the devserver `serveradmin` scenario's READY
//! (`fixtures/gateway/serveradmin_ready.json`: the user owns "Forked") and its moderator
//! variant (the user's highest role is Moderators, with MANAGE_ROLES: Admins and Moderators
//! are locked).

use flaxative_core::ApiResult;
use flaxative_core::admin::AdminAction;
use flaxative_core::admin::guild::GuildTab;
use flaxative_core::admin::perm_spec;
use flaxative_core::admin::roles::{
    self as core_roles, RoleAction, RoleEdit, RoleMove, RoleMoveTarget,
};
use flaxative_core::chat::Confirm;
use flaxative_core::{App, CoreConfig, CoreEvent, IdKind, UserAction};
use flaxative_ui::screens::entity_settings::guild::{self, Message, role_editor, roles};
use flaxative_ui::screens::entity_settings::permission_list;
use flaxative_ui::screens::main::media;
use flaxative_ui::screens::main::message_actions::confirm;
use fluxer_proto::Snowflake;
use std::time::{Duration, Instant};

use iced::{Event, Point, Rectangle, Size, mouse, window};
use secrecy::SecretString;
use url::Url;

mod common;
mod headless;
use common::{GUILD, LOGIN_OK, WELL_KNOWN, dispatch};
use headless::Harness;

const READY: &str = include_str!("../../../fixtures/gateway/serveradmin_ready.json");
const MODERATOR_READY: &str =
    include_str!("../../../fixtures/gateway/serveradmin_moderator_ready.json");
const ADMINS: Snowflake = Snowflake(1_554_245_932_155_928_570);
const HELPERS: Snowflake = Snowflake(1_554_245_932_155_928_580);
const MEMBERS: Snowflake = Snowflake(1_554_245_932_155_928_590);
/// `assert_eq!` over the `Debug` forms (`UserAction` is not `PartialEq`).
macro_rules! assert_dbg {
    ($left:expr, $right:expr $(,)?) => {
        assert_eq!(format!("{:?}", $left), format!("{:?}", $right))
    };
    ($left:expr, $right:expr, $($arg:tt)+) => {
        assert_eq!(format!("{:?}", $left), format!("{:?}", $right), $($arg)+)
    };
}

/// The window the screen is laid out in: tall enough for the whole editor.
const WINDOW: Size = Size::new(1280.0, 1200.0);

/// Logged in to `ready` with the community settings of "Forked" open on Roles.
fn on_roles(ready: &str) -> App {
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
    app.apply(CoreEvent::User(UserAction::Admin(
        AdminAction::OpenGuildSettings {
            guild_id: GUILD,
            tab: Some(GuildTab::Roles),
        },
    )));
    assert_dbg!(
        app.admin
            .guild_settings
            .as_ref()
            .map(|settings| settings.tab),
        Some(GuildTab::Roles),
        "the Roles tab opens"
    );
    app
}

fn owner() -> App {
    on_roles(READY)
}

fn moderator() -> App {
    on_roles(MODERATOR_READY)
}

fn role_action(action: RoleAction) -> UserAction {
    UserAction::Admin(AdminAction::Role(action))
}

fn select(app: &mut App, role: Snowflake) {
    app.apply(CoreEvent::User(role_action(RoleAction::Select(role))));
}

fn screen<'a>(
    app: &'a App,
    state: &'a guild::State,
    media: &'a media::State,
) -> flaxative_ui::Element<'a, Message> {
    let model = guild::model(app).expect("community settings are open");
    guild::view(app, &model, state, media)
}

fn texts_of(app: &App, state: &guild::State) -> Vec<String> {
    let media = media::State::default();
    let mut harness = Harness::sized(WINDOW);
    let mut frame = harness.frame(screen(app, state, &media));
    harness.texts(&mut frame)
}

fn placed_of(app: &App, state: &guild::State) -> Vec<(String, Rectangle)> {
    let media = media::State::default();
    let mut harness = Harness::sized(WINDOW);
    let mut frame = harness.frame(screen(app, state, &media));
    harness.placed(&mut frame)
}

fn bounds_of(placed: &[(String, Rectangle)], label: &str) -> Rectangle {
    placed
        .iter()
        .find(|(text, _)| text == label)
        .map(|(_, bounds)| *bounds)
        .unwrap_or_else(|| panic!("no text {label:?} in {placed:?}"))
}

/// A click of `button` at `at` on the screen; what it published.
fn click_at(app: &App, state: &guild::State, at: Point, button: mouse::Button) -> Vec<Message> {
    let media = media::State::default();
    let mut harness = Harness::sized(WINDOW);
    let mut frame = harness.frame(screen(app, state, &media));
    harness.click(&mut frame, at, button)
}

fn click(app: &App, state: &guild::State, label: &str) -> Vec<Message> {
    let at = bounds_of(&placed_of(app, state), label).center();
    click_at(app, state, at, mouse::Button::Left)
}

/// What the store is told for `messages`, in order.
fn actions(app: &App, state: &mut guild::State, messages: Vec<Message>) -> Vec<UserAction> {
    messages
        .into_iter()
        .flat_map(|message| guild::update(state, message, app))
        .collect()
}

/// Whether hovering the row of `label` from its name to the sidebar's end shows the
/// locked-role tooltip ([`core_roles::ROLE_LOCKED`]).
fn shows_lock_tooltip(app: &App, state: &guild::State, label: &str) -> bool {
    let row = bounds_of(&placed_of(app, state), label);
    let media = media::State::default();
    let mut harness = Harness::sized(WINDOW);
    let mut x = row.x;
    while x < row.x + 320.0 {
        let at = Point::new(x, row.center_y());
        let mut frame = harness.frame(screen(app, state, &media));
        harness.event(
            &mut frame,
            at,
            &Event::Mouse(mouse::Event::CursorMoved { position: at }),
        );
        // iced's tooltip card takes no part in operations, so its text cannot be read
        // here; that it floats can (the row has no other overlay).
        if harness.overlay(&mut frame).is_some() {
            return true;
        }
        x += 4.0;
    }
    false
}

/// A press on the row of `from`, a move past the threshold, a move to `to` and a release
/// there; what the screen published.
fn drag(app: &App, state: &guild::State, from: &str, to: Point) -> Vec<Message> {
    let start = bounds_of(&placed_of(app, state), from).center();
    let media = media::State::default();
    let mut harness = Harness::sized(WINDOW);
    let mut frame = harness.frame(screen(app, state, &media));
    let mut published = harness.event(
        &mut frame,
        start,
        &Event::Mouse(mouse::Event::ButtonPressed(mouse::Button::Left)),
    );
    for point in [Point::new(start.x, start.y + 12.0), to] {
        published.extend(harness.event(
            &mut frame,
            point,
            &Event::Mouse(mouse::Event::CursorMoved { position: point }),
        ));
    }
    published.extend(harness.event(
        &mut frame,
        to,
        &Event::Mouse(mouse::Event::ButtonReleased(mouse::Button::Left)),
    ));
    published
}

/// The sidebar's texts: from the community's name to the header's title.
fn sidebar(texts: &[String]) -> Vec<&str> {
    let start = texts
        .iter()
        .position(|text| text == "Forked")
        .expect("the sidebar title");
    texts[start + 1..]
        .iter()
        .map(String::as_str)
        .filter(|text| !text.is_empty())
        .collect()
}

#[test]
fn list_rows_and_lock_icons() {
    let state = guild::State::default();
    let app = owner();
    let texts = texts_of(&app, &state);
    let rows = sidebar(&texts);
    // "Back to settings", the list's title, "Create role", the roles highest first with
    // @everyone last (Helpers and Members share position 1: the lower id is higher).
    assert_dbg!(
        &rows[..8],
        [
            roles::BACK_TO_SETTINGS,
            "ROLES",
            core_roles::CREATE_ROLE,
            "Admins",
            "Moderators",
            "Helpers",
            "Members",
            "@everyone",
        ],
        "{rows:?}"
    );
    // The owner manages every role: no lock.
    for name in ["Admins", "Moderators", "Helpers"] {
        assert!(!shows_lock_tooltip(&app, &state, name), "{name}");
    }

    // The moderator: the roles at or above Moderators are locked, with the tooltip.
    let app = moderator();
    for name in ["Admins", "Moderators"] {
        assert!(shows_lock_tooltip(&app, &state, name), "{name}");
    }
    for name in ["Helpers", "Members", "@everyone"] {
        assert!(!shows_lock_tooltip(&app, &state, name), "{name}");
    }

    // A row selects its role.
    let clicked = click(&app, &state, "Helpers");
    let mut local = guild::State::default();
    assert_dbg!(
        actions(&app, &mut local, clicked),
        [role_action(RoleAction::Select(HELPERS))]
    );

    // "Back to settings" shows the tabs again, with "Back to roles" above them.
    let mut state = guild::State::default();
    let clicked = click(&app, &state, roles::BACK_TO_SETTINGS);
    assert!(actions(&app, &mut state, clicked).is_empty());
    let texts = texts_of(&app, &state);
    let rows = sidebar(&texts);
    assert_dbg!(rows[0], roles::BACK_TO_ROLES, "{rows:?}");
    assert!(rows.contains(&"Bans"), "{rows:?}");
    assert!(!rows.contains(&"Admins"), "{rows:?}");
    let clicked = click(&app, &state, roles::BACK_TO_ROLES);
    assert!(actions(&app, &mut state, clicked).is_empty());
    let texts = texts_of(&app, &state);
    assert!(sidebar(&texts).contains(&"Admins"));
}

#[test]
fn drag_emits_role_move() {
    let state = guild::State::default();
    let app = owner();
    let placed = placed_of(&app, &state);
    let admins = bounds_of(&placed, "Admins");
    // Into the upper half of Admins: above it.
    let published = drag(
        &app,
        &state,
        "Members",
        Point::new(admins.center_x(), admins.y + 1.0),
    );
    let mut local = guild::State::default();
    assert_dbg!(
        actions(&app, &mut local, published),
        [role_action(RoleAction::Move(RoleMove {
            role: MEMBERS,
            target: RoleMoveTarget::Above(ADMINS),
        }))]
    );
    // Into the lower half of Helpers: below it.
    let helpers = bounds_of(&placed, "Helpers");
    let published = drag(
        &app,
        &state,
        "Admins",
        Point::new(helpers.center_x(), helpers.y + helpers.height + 2.0),
    );
    assert_dbg!(
        actions(&app, &mut local, published),
        [role_action(RoleAction::Move(RoleMove {
            role: ADMINS,
            target: RoleMoveTarget::Below(HELPERS),
        }))]
    );
}

/// How many roles [`many_roles`] adds below Members.
const EXTRA_ROLES: u64 = 30;
/// A window too short for the list of [`many_roles`].
const SHORT_WINDOW: Size = Size::new(1280.0, 600.0);

/// [`owner`] with [`EXTRA_ROLES`] more roles ("Role 00", …) below Members, through
/// `GUILD_ROLE_CREATE`: more than the sidebar shows at once.
fn many_roles() -> App {
    let mut app = owner();
    for index in 0..EXTRA_ROLES {
        let frame = serde_json::json!({
            "op": 0,
            "t": "GUILD_ROLE_CREATE",
            "s": 100 + index,
            "d": {
                "guild_id": GUILD.0.to_string(),
                "role": {
                    "id": (1_554_245_932_155_929_000 + index).to_string(),
                    "name": format!("Role {index:02}"),
                    "color": 0,
                    "position": 1,
                    "hoist_position": null,
                    "permissions": "0",
                    "hoist": false,
                    "mentionable": false,
                    "icon": null,
                    "unicode_emoji": null,
                },
            },
        });
        app.apply(CoreEvent::Gateway(dispatch(&frame.to_string())));
    }
    app
}

/// A drag of `from` to `to` in `size`, with `frames` redraws (16 ms apart) while the pointer
/// rests at `to`, then a release there; what the screen published.
fn drag_and_hold(app: &App, size: Size, from: &str, to: Point, frames: u64) -> Vec<Message> {
    let state = guild::State::default();
    let media = media::State::default();
    let mut harness = Harness::sized(size);
    let mut frame = harness.frame(screen(app, &state, &media));
    let start = bounds_of(&harness.placed(&mut frame), from).center();
    let mut published = harness.event(
        &mut frame,
        start,
        &Event::Mouse(mouse::Event::ButtonPressed(mouse::Button::Left)),
    );
    for point in [Point::new(start.x, start.y + 12.0), to] {
        published.extend(harness.event(
            &mut frame,
            point,
            &Event::Mouse(mouse::Event::CursorMoved { position: point }),
        ));
    }
    let t0 = Instant::now();
    for index in 0..frames {
        published.extend(harness.event(
            &mut frame,
            to,
            &Event::Window(window::Event::RedrawRequested(
                t0 + Duration::from_millis(16 * index),
            )),
        ));
    }
    published.extend(harness.event(
        &mut frame,
        to,
        &Event::Mouse(mouse::Event::ButtonReleased(mouse::Button::Left)),
    ));
    published
}

/// The role a drag dropped next to.
fn moved_next_to(app: &App, published: Vec<Message>) -> Snowflake {
    let mut local = guild::State::default();
    let sent = actions(app, &mut local, published);
    match sent.as_slice() {
        [
            UserAction::Admin(AdminAction::Role(RoleAction::Move(RoleMove {
                target: RoleMoveTarget::Above(role) | RoleMoveTarget::Below(role),
                ..
            }))),
        ] => *role,
        other => panic!("expected one move, got {other:?}"),
    }
}

#[test]
fn list_scrolls_while_dragging_near_its_edges() {
    let app = many_roles();
    let media = media::State::default();
    let state = guild::State::default();
    let mut harness = Harness::sized(SHORT_WINDOW);
    let mut frame = harness.frame(screen(&app, &state, &media));
    let placed = harness.placed(&mut frame);
    let helpers = bounds_of(&placed, "Helpers");
    // The list overflows the window: its last roles are below the window's bottom.
    let last = bounds_of(&placed, &format!("Role {:02}", EXTRA_ROLES - 1));
    assert!(last.y > SHORT_WINDOW.height, "{last:?}");
    let shown = |role: Snowflake| {
        let name = core_roles::model(&app)
            .expect("roles")
            .list
            .into_iter()
            .find(|row| row.id == role)
            .map(|row| row.name)
            .expect("a listed role");
        bounds_of(&placed, &name)
    };

    // Held within the edge zone of the window's bottom, the list scrolls down: the drop lands
    // next to a role that was below the window.
    let edge = Point::new(helpers.center_x(), SHORT_WINDOW.height - 6.0);
    let published = drag_and_hold(&app, SHORT_WINDOW, "Helpers", edge, 40);
    let role = moved_next_to(&app, published);
    assert!(
        shown(role).y > SHORT_WINDOW.height,
        "the list did not scroll while a role was dragged at its bottom edge: dropped next to {:?}",
        shown(role)
    );
    // Without the frames it does not: the same release lands next to a role in view.
    let published = drag_and_hold(&app, SHORT_WINDOW, "Helpers", edge, 0);
    let role = moved_next_to(&app, published);
    assert!(shown(role).y < SHORT_WINDOW.height, "{:?}", shown(role));
}

#[test]
fn locked_row_not_draggable() {
    let state = guild::State::default();
    let app = moderator();
    let placed = placed_of(&app, &state);
    let members = bounds_of(&placed, "Members");
    // A locked row does not start a drag.
    let published = drag(
        &app,
        &state,
        "Admins",
        Point::new(members.center_x(), members.y + members.height - 1.0),
    );
    let mut local = guild::State::default();
    let sent = actions(&app, &mut local, published);
    assert!(
        !sent.iter().any(|action| matches!(
            action,
            UserAction::Admin(AdminAction::Role(RoleAction::Move(_)))
        )),
        "{sent:?}"
    );
    // @everyone neither.
    let helpers = bounds_of(&placed, "Helpers");
    let published = drag(
        &app,
        &state,
        "@everyone",
        Point::new(helpers.center_x(), helpers.y + 1.0),
    );
    let sent = actions(&app, &mut local, published);
    assert!(
        !sent.iter().any(|action| matches!(
            action,
            UserAction::Admin(AdminAction::Role(RoleAction::Move(_)))
        )),
        "{sent:?}"
    );
    // Nothing is dropped right above a locked role: Helpers onto the gap above Moderators.
    let moderators = bounds_of(&placed, "Moderators");
    let published = drag(
        &app,
        &state,
        "Helpers",
        Point::new(moderators.center_x(), moderators.y + 1.0),
    );
    let sent = actions(&app, &mut local, published);
    assert!(
        !sent.iter().any(|action| matches!(
            action,
            UserAction::Admin(AdminAction::Role(RoleAction::Move(_)))
        )),
        "{sent:?}"
    );
    // A row the moderator manages moves below another: Members above Helpers.
    let published = drag(
        &app,
        &state,
        "Members",
        Point::new(helpers.center_x(), helpers.y + 1.0),
    );
    assert_dbg!(
        actions(&app, &mut local, published),
        [role_action(RoleAction::Move(RoleMove {
            role: MEMBERS,
            target: RoleMoveTarget::Above(HELPERS),
        }))]
    );
}

#[test]
fn create_button_only_with_permission() {
    let app = owner();
    let mut state = guild::State::default();
    let clicked = click(&app, &state, core_roles::CREATE_ROLE);
    assert_dbg!(
        actions(&app, &mut state, clicked),
        [role_action(RoleAction::Create)]
    );
    // Without MANAGE_ROLES the button is there but does nothing (`disabled={!canManageRoles}`).
    let mut model = core_roles::model(&app).expect("the Roles tab");
    model.can_create = false;
    let roles_state = roles::State::default();
    let mut harness = Harness::sized(WINDOW);
    let mut frame = harness.frame(roles::sidebar(&model, &roles_state));
    let placed = harness.placed(&mut frame);
    let at = bounds_of(&placed, core_roles::CREATE_ROLE).center();
    let published = harness.click(&mut frame, at, mouse::Button::Left);
    assert!(published.is_empty(), "{published:?}");
}

#[test]
fn editor_fields_emit_edits() {
    let mut app = owner();
    select(&mut app, HELPERS);
    let mut state = guild::State::default();
    let texts = texts_of(&app, &state);
    for shown in [
        "Edit \"Helpers\"",
        role_editor::CONFIGURE,
        "DISPLAY",
        role_editor::ROLE_NAME,
        role_editor::SHOW_SEPARATELY,
        role_editor::SHOW_SEPARATELY_DESCRIPTION,
        role_editor::ALLOW_MENTIONS,
        core_roles::DELETE_ROLE,
    ] {
        assert!(texts.iter().any(|text| text == shown), "{shown}: {texts:?}");
    }
    assert!(
        texts
            .iter()
            .any(|text| text == &role_editor::allow_mentions_description()),
        "{texts:?}"
    );
    let edit = |edit: RoleEdit| vec![role_action(RoleAction::Edit(edit))];
    let cases = [
        (
            roles::Message::Name("Helpers+".to_owned()),
            RoleEdit {
                name: Some("Helpers+".to_owned()),
                ..RoleEdit::default()
            },
        ),
        (
            roles::Message::Color(0x00ff_0000),
            RoleEdit {
                color: Some(0x00ff_0000),
                ..RoleEdit::default()
            },
        ),
        (
            roles::Message::Hoist(false),
            RoleEdit {
                hoist: Some(false),
                ..RoleEdit::default()
            },
        ),
        (
            roles::Message::Mentionable(false),
            RoleEdit {
                mentionable: Some(false),
                ..RoleEdit::default()
            },
        ),
    ];
    for (message, expected) in cases {
        assert_dbg!(
            guild::update(&mut state, Message::Roles(message.clone()), &app),
            edit(expected),
            "{message:?}"
        );
    }
    // The switch itself: a click right of its label flips it.
    let placed = placed_of(&app, &state);
    let label = bounds_of(&placed, role_editor::SHOW_SEPARATELY);
    let below = bounds_of(&placed, role_editor::SHOW_SEPARATELY_DESCRIPTION);
    let middle = (label.y + below.y + below.height) / 2.0;
    let mut flipped = Vec::new();
    let mut x = label.x + label.width;
    while flipped.is_empty() && x < WINDOW.width {
        flipped = click_at(&app, &state, Point::new(x, middle), mouse::Button::Left);
        x += 8.0;
    }
    assert_dbg!(
        actions(&app, &mut state, flipped),
        edit(RoleEdit {
            hoist: Some(false),
            ..RoleEdit::default()
        })
    );
    // An edit shows at once: the name in the title and the list.
    for action in guild::update(
        &mut state,
        Message::Roles(roles::Message::Name("Helpers+".to_owned())),
        &app,
    ) {
        app.apply(CoreEvent::User(action));
    }
    let texts = texts_of(&app, &state);
    assert!(
        texts.iter().any(|text| text == "Edit \"Helpers+\""),
        "{texts:?}"
    );

    // A locked role: the fields are there and send nothing.
    let mut app = moderator();
    select(&mut app, ADMINS);
    let texts = texts_of(&app, &state);
    assert!(
        texts.iter().any(|text| text == role_editor::ROLE_NAME),
        "{texts:?}"
    );
    for message in [
        roles::Message::Name("x".to_owned()),
        roles::Message::Hoist(false),
        roles::Message::Color(1),
        roles::Message::Delete,
    ] {
        assert!(
            guild::update(&mut state, Message::Roles(message.clone()), &app).is_empty(),
            "{message:?}"
        );
    }
    let placed = placed_of(&app, &state);
    let label = bounds_of(&placed, role_editor::SHOW_SEPARATELY);
    let below = bounds_of(&placed, role_editor::SHOW_SEPARATELY_DESCRIPTION);
    let middle = (label.y + below.y + below.height) / 2.0;
    let mut x = label.x + label.width;
    while x < WINDOW.width {
        let published = click_at(&app, &state, Point::new(x, middle), mouse::Button::Left);
        assert!(published.is_empty(), "{published:?} at {x}");
        x += 8.0;
    }
}

#[test]
fn everyone_has_no_display_fields() {
    let mut app = owner();
    select(&mut app, GUILD);
    let state = guild::State::default();
    let texts = texts_of(&app, &state);
    assert!(
        texts.iter().any(|text| text == "Edit \"@everyone\""),
        "{texts:?}"
    );
    for gone in [
        role_editor::ROLE_NAME,
        role_editor::SHOW_SEPARATELY,
        role_editor::ALLOW_MENTIONS,
        core_roles::DELETE_ROLE,
    ] {
        assert!(!texts.iter().any(|text| text == gone), "{gone}: {texts:?}");
    }
}

#[test]
fn context_menu_rows() {
    let app = owner();
    let mut state = guild::State::default();
    // A right press on a row opens the role's menu there.
    let at = bounds_of(&placed_of(&app, &state), "Helpers").center();
    let opened = click_at(&app, &state, at, mouse::Button::Right);
    assert!(actions(&app, &mut state, opened).is_empty());
    assert_dbg!(state.roles.menu.map(|(role, _)| role), Some(HELPERS));
    let media = media::State::default();
    let mut harness = Harness::sized(WINDOW);
    let mut frame = harness.frame(screen(&app, &state, &media));
    let floating: Vec<String> = harness
        .overlay(&mut frame)
        .unwrap_or_default()
        .into_iter()
        .map(|(text, _)| text)
        .collect();
    let texts = if floating.is_empty() {
        harness.texts(&mut frame)
    } else {
        floating
    };
    // The menu is drawn last, over the screen (the editor has its own "Delete role").
    let rows: Vec<&str> = texts
        .iter()
        .rev()
        .map(String::as_str)
        .filter(|text| {
            [
                core_roles::COPY_ROLE_ID,
                core_roles::DUPLICATE_ROLE,
                core_roles::DELETE_ROLE,
            ]
            .contains(text)
        })
        .take(3)
        .collect::<Vec<_>>()
        .into_iter()
        .rev()
        .collect();
    assert_dbg!(
        rows,
        [
            core_roles::COPY_ROLE_ID,
            core_roles::DUPLICATE_ROLE,
            core_roles::DELETE_ROLE,
        ]
    );
    // Each row sends the store's action; the menu closes.
    let cases = [
        (0, UserAction::CopyId(IdKind::Role, HELPERS)),
        (1, role_action(RoleAction::Duplicate(HELPERS))),
        // Index 2 is the separator before the danger group.
        (
            3,
            role_action(RoleAction::Delete {
                role_id: HELPERS,
                confirmed: true,
            }),
        ),
    ];
    for (index, expected) in cases {
        let mut local = state.clone();
        assert_dbg!(
            guild::update(
                &mut local,
                Message::Roles(roles::Message::MenuPick(index)),
                &app
            ),
            [expected]
        );
        assert!(local.roles.menu.is_none());
    }
    // Escape closes it.
    let mut local = state.clone();
    assert_dbg!(
        guild::escape(&mut local, &app),
        Some(Vec::<UserAction>::new())
    );
    assert!(local.roles.menu.is_none());

    // @everyone: "Copy role ID" and "Duplicate role" only.
    let menu = core_roles::context_menu(&app, GUILD);
    let labels: Vec<&str> = menu
        .groups
        .iter()
        .flatten()
        .map(|item| item.label.as_str())
        .collect();
    assert_dbg!(
        labels,
        [core_roles::COPY_ROLE_ID, core_roles::DUPLICATE_ROLE]
    );
}

#[test]
fn delete_confirm_strings() {
    let mut app = owner();
    select(&mut app, HELPERS);
    let mut state = guild::State::default();
    let clicked = click(&app, &state, core_roles::DELETE_ROLE);
    let sent = actions(&app, &mut state, clicked);
    assert_dbg!(
        sent,
        [role_action(RoleAction::Delete {
            role_id: HELPERS,
            confirmed: false,
        })]
    );
    for action in sent {
        app.apply(CoreEvent::User(action));
    }
    assert_dbg!(
        app.chat.confirm,
        Some(Confirm::DeleteRole {
            guild_id: GUILD,
            role_id: HELPERS,
        })
    );
    // The confirm, over the settings (`GuildRolesTab.handleDeleteRole`).
    let shown = confirm::model(&app, &Default::default()).expect("the confirm");
    assert_dbg!(shown.title, core_roles::DELETE_ROLE);
    assert_dbg!(
        shown.body,
        "Are you sure you want to delete the Helpers role? Any members with this role will no longer have it."
    );
    assert_dbg!(shown.primary, core_roles::DELETE_ROLE);
    assert!(shown.danger);
    let texts = texts_of(&app, &state);
    for text in [shown.body.as_str(), confirm::CANCEL] {
        assert!(texts.iter().any(|shown| shown == text), "{text}: {texts:?}");
    }
    // Its buttons: the primary deletes, Cancel closes.
    assert_dbg!(
        guild::update(
            &mut state,
            Message::Confirm(confirm::Message::Confirm),
            &app
        ),
        [role_action(RoleAction::Delete {
            role_id: HELPERS,
            confirmed: true,
        })]
    );
    assert_dbg!(
        guild::update(&mut state, Message::Confirm(confirm::Message::Cancel), &app),
        [UserAction::CloseConfirm]
    );
    // Escape closes the confirm before the settings.
    assert_dbg!(
        guild::escape(&mut state, &app),
        Some(vec![UserAction::CloseConfirm])
    );
}

// ---- The permission list (Server administration 26; `DLG/shared/PermissionComponents.tsx`
// `PermissionRoleCategory`, `RoleEditor.tsx`'s permission section). ----

/// The selected role's editor as the store models it.
fn editor_of(app: &App) -> core_roles::RoleEditorModel {
    core_roles::model(app)
        .and_then(|model| model.editor)
        .expect("a role is open in the editor")
}

/// Whether hovering the row titled `title` from its title to the page's end shows a
/// tooltip.
fn shows_tooltip_over(app: &App, state: &guild::State, title: &str) -> bool {
    let row = bounds_of(&placed_of(app, state), title);
    let media = media::State::default();
    let mut harness = Harness::sized(WINDOW);
    let mut x = row.x;
    while x < WINDOW.width {
        let at = Point::new(x, row.center_y());
        let mut frame = harness.frame(screen(app, state, &media));
        harness.event(
            &mut frame,
            at,
            &Event::Mouse(mouse::Event::CursorMoved { position: at }),
        );
        if harness.overlay(&mut frame).is_some() {
            return true;
        }
        x += 8.0;
    }
    false
}

/// Every press along the row titled `title`, from its title to the page's end: what each
/// published.
fn clicks_along(app: &App, state: &guild::State, title: &str) -> Vec<Message> {
    let row = bounds_of(&placed_of(app, state), title);
    let mut published = Vec::new();
    let mut x = row.x + row.width + 4.0;
    while x < WINDOW.width {
        published.extend(click_at(
            app,
            state,
            Point::new(x, row.center_y()),
            mouse::Button::Left,
        ));
        x += 8.0;
    }
    published
}

#[test]
fn groups_and_rows_from_core_model() {
    let mut app = owner();
    select(&mut app, HELPERS);
    let state = guild::State::default();
    let texts = texts_of(&app, &state);
    for shown in [
        permission_list::CLEAR_HELP,
        core_roles::CLEAR_PERMISSIONS,
        "PERMISSIONS",
    ] {
        assert!(texts.iter().any(|text| text == shown), "{shown}: {texts:?}");
    }
    let editor = editor_of(&app);
    assert!(editor.groups.len() >= 5, "{:?}", editor.groups);
    // Every group's heading (uppercase, as `.roleCategoryTitle`) and every row's title and
    // description, in the store's order.
    let mut expected = Vec::new();
    for group in &editor.groups {
        expected.push(group.title.to_uppercase());
        for row in &group.rows {
            expected.push(row.title.to_owned());
            expected.push(row.description.to_owned());
        }
    }
    let shown: Vec<&String> = texts
        .iter()
        .filter(|text| expected.contains(text))
        .collect();
    assert_eq!(
        shown.iter().map(|text| text.as_str()).collect::<Vec<_>>(),
        expected.iter().map(String::as_str).collect::<Vec<_>>(),
    );
    // @everyone has the list too.
    select(&mut app, GUILD);
    let texts = texts_of(&app, &state);
    let first = &editor_of(&app).groups[0].rows[0];
    assert!(texts.iter().any(|text| text == first.title), "{texts:?}");
}

#[test]
fn switch_emits_toggle() {
    let mut app = owner();
    select(&mut app, HELPERS);
    let mut state = guild::State::default();
    let row = editor_of(&app).groups[0].rows[0].clone();
    assert!(row.disabled.is_none());
    assert_dbg!(
        guild::update(
            &mut state,
            Message::Roles(roles::Message::TogglePermission(row.permission)),
            &app
        ),
        [role_action(RoleAction::TogglePermission(row.permission))]
    );
    // The switch, and the label beside it (`FormSwitch`'s clickable label), flip it.
    let published = clicks_along(&app, &state, row.title);
    assert!(!published.is_empty());
    for message in &published {
        assert_dbg!(
            message,
            Message::Roles(roles::Message::TogglePermission(row.permission))
        );
    }
    let clicked = click(&app, &state, row.title);
    assert_dbg!(
        actions(&app, &mut state, clicked),
        [role_action(RoleAction::TogglePermission(row.permission))]
    );
    // The flip shows at once.
    let before = row.on;
    app.apply(CoreEvent::User(role_action(RoleAction::TogglePermission(
        row.permission,
    ))));
    assert_eq!(editor_of(&app).groups[0].rows[0].on, !before);
}

#[test]
fn disabled_switch_emits_nothing_and_shows_reason() {
    // A locked role: every switch is disabled and says why.
    let mut app = moderator();
    select(&mut app, ADMINS);
    let mut state = guild::State::default();
    let editor = editor_of(&app);
    let row = editor.groups[0].rows[0].clone();
    assert_eq!(
        row.disabled_text(),
        Some("You cannot edit a role at or above your highest role")
    );
    assert!(
        guild::update(
            &mut state,
            Message::Roles(roles::Message::TogglePermission(row.permission)),
            &app
        )
        .is_empty()
    );
    let published = clicks_along(&app, &state, row.title);
    assert!(published.is_empty(), "{published:?}");
    assert!(click(&app, &state, row.title).is_empty());
    assert!(shows_tooltip_over(&app, &state, row.title));

    // A role the moderator may edit: a permission they lack is disabled, one they have
    // is not and shows no tooltip.
    select(&mut app, HELPERS);
    let editor = editor_of(&app);
    let rows: Vec<_> = editor.groups.iter().flat_map(|group| &group.rows).collect();
    let lacking = rows
        .iter()
        .find(|row| row.disabled == Some(perm_spec::DisabledReason::CannotGrantWhatYouLack))
        .expect("a permission the moderator lacks");
    assert!(
        guild::update(
            &mut state,
            Message::Roles(roles::Message::TogglePermission(lacking.permission)),
            &app
        )
        .is_empty()
    );
    assert!(clicks_along(&app, &state, lacking.title).is_empty());
    assert!(shows_tooltip_over(&app, &state, lacking.title));
    let free = rows
        .iter()
        .find(|row| row.disabled.is_none())
        .expect("a permission the moderator may grant");
    assert!(!shows_tooltip_over(&app, &state, free.title));
    assert!(!clicks_along(&app, &state, free.title).is_empty());
}

#[test]
fn search_filters_rows() {
    let mut app = owner();
    select(&mut app, HELPERS);
    let mut state = guild::State::default();
    assert_dbg!(
        guild::update(
            &mut state,
            Message::Roles(roles::Message::SearchPermissions("ban".to_owned())),
            &app
        ),
        [role_action(RoleAction::Search("ban".to_owned()))]
    );
    // The field under the "Permissions" subtitle (its bottom margin 10 px, the field
    // 40 px high): a key typed into it is the query.
    let placed = placed_of(&app, &state);
    let subtitle = bounds_of(&placed, "PERMISSIONS");
    let field = Point::new(
        subtitle.x + 200.0,
        subtitle.y + subtitle.height + 10.0 + 20.0,
    );
    let typed = {
        let media = media::State::default();
        let mut harness = Harness::sized(WINDOW);
        let mut frame = harness.frame(screen(&app, &state, &media));
        harness.click(&mut frame, field, mouse::Button::Left);
        harness.event(
            &mut frame,
            field,
            &Event::Keyboard(iced::keyboard::Event::KeyPressed {
                key: iced::keyboard::Key::Character("b".into()),
                modified_key: iced::keyboard::Key::Character("b".into()),
                physical_key: iced::keyboard::key::Physical::Code(iced::keyboard::key::Code::KeyB),
                location: iced::keyboard::Location::Standard,
                modifiers: iced::keyboard::Modifiers::default(),
                text: Some("b".into()),
                repeat: false,
            }),
        )
    };
    assert_dbg!(
        typed,
        [Message::Roles(roles::Message::SearchPermissions(
            "b".to_owned()
        ))]
    );
    app.apply(CoreEvent::User(role_action(RoleAction::Search(
        "ban".to_owned(),
    ))));
    let editor = editor_of(&app);
    let all = core_roles::model(&owner())
        .and_then(|model| model.editor)
        .expect("editor");
    let kept: Vec<&str> = editor
        .groups
        .iter()
        .flat_map(|group| group.rows.iter().map(|row| row.title))
        .collect();
    assert!(!kept.is_empty());
    let texts = texts_of(&app, &state);
    for group in &all.groups {
        for row in &group.rows {
            assert_eq!(
                texts.iter().any(|text| text == row.title),
                kept.contains(&row.title),
                "{}: {texts:?}",
                row.title
            );
        }
    }
    assert!(
        !texts
            .iter()
            .any(|text| text == permission_list::NO_PERMISSIONS_FOUND)
    );
    // Nothing matches: the empty state.
    app.apply(CoreEvent::User(role_action(RoleAction::Search(
        "zzzzqq".to_owned(),
    ))));
    let texts = texts_of(&app, &state);
    assert!(
        texts
            .iter()
            .any(|text| text == permission_list::NO_PERMISSIONS_FOUND),
        "{texts:?}"
    );
}

#[test]
fn clear_permissions() {
    let mut app = owner();
    select(&mut app, HELPERS);
    let mut state = guild::State::default();
    let clicked = click(&app, &state, core_roles::CLEAR_PERMISSIONS);
    assert_dbg!(clicked, [Message::Roles(roles::Message::ClearPermissions)]);
    assert_dbg!(
        actions(&app, &mut state, clicked),
        [role_action(RoleAction::ClearPermissions)]
    );
    // A locked role: the button is disabled and the message sends nothing.
    let mut app = moderator();
    select(&mut app, ADMINS);
    assert!(click(&app, &state, core_roles::CLEAR_PERMISSIONS).is_empty());
    assert!(
        guild::update(
            &mut state,
            Message::Roles(roles::Message::ClearPermissions),
            &app
        )
        .is_empty()
    );
}
