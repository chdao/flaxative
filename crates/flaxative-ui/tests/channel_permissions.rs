//! Channel settings → Permissions (Server administration 31; `CT/ChannelPermissionsTab.tsx`,
//! `CT/channel_permissions_tab/{ChannelPermissionsSidebar,OverwriteItem,PermissionEditorPanel,
//! SyncWithParentBanner,OverwriteContextMenu}.tsx`, `DLG/shared/AddOverridePopout.tsx`),
//! without a window, over the devserver `serveradmin` scenario's READY
//! (`fixtures/gateway/serveradmin_ready.json`: the user owns "Forked"; #general is synced
//! with its category Lobby, #announcements is not) and its moderator variant (the user's
//! highest role is Moderators, with MANAGE_CHANNELS and MANAGE_ROLES).

use flaxative_core::admin::channel::ChannelTab;
use flaxative_core::admin::overwrites::{
    self as core_overwrites, ACCESS_OVERRIDES, ADD_OVERRIDE, DELETE_ROLE, OverwriteEditorModel,
    REMOVE_OVERRIDE, SET_ALL_HINT, SYNC_WITH_CATEGORY,
};
use flaxative_core::admin::perm_spec::DisabledReason;
use flaxative_core::admin::{AdminAction, OverwriteAction, OverwriteTarget, TriState};
use flaxative_core::{ApiResult, App, CoreConfig, CoreEvent, UserAction};
use flaxative_ui::screens::entity_settings::channel::{
    self, Message, State, add_override, permissions,
};
use flaxative_ui::screens::main::media;
use fluxer_proto::Snowflake;
use iced::{Event, Point, Rectangle, Size, mouse};
use secrecy::SecretString;
use serde_json::{Value, json};
use url::Url;

mod common;
mod headless;
use common::{GUILD, LOGIN_OK, WELL_KNOWN, dispatch};
use headless::Harness;

const READY: &str = include_str!("../../../fixtures/gateway/serveradmin_ready.json");
const MODERATOR_READY: &str =
    include_str!("../../../fixtures/gateway/serveradmin_moderator_ready.json");

/// The channels of "Forked" in the scenario.
const LOBBY: Snowflake = Snowflake(1_554_245_919_271_026_688);
const GENERAL: Snowflake = Snowflake(1_554_245_923_565_993_984);
const ANNOUNCEMENTS: Snowflake = Snowflake(1_554_245_923_565_993_987);
/// Its roles.
const MODERATORS: Snowflake = Snowflake(1_554_245_932_155_928_576);
const HELPERS: Snowflake = Snowflake(1_554_245_932_155_928_580);
/// A member, nicknamed "ada".
const ADA: Snowflake = Snowflake(1_554_240_000_000_000_002);

/// The window the screen is laid out in: tall enough for the whole editor.
const WINDOW: Size = Size::new(1280.0, 2400.0);

/// `assert_eq!` over the `Debug` forms (`UserAction` is not `PartialEq`).
macro_rules! assert_dbg {
    ($left:expr, $right:expr $(,)?) => {
        assert_eq!(format!("{:?}", $left), format!("{:?}", $right))
    };
    ($left:expr, $right:expr, $($arg:tt)+) => {
        assert_eq!(format!("{:?}", $left), format!("{:?}", $right), $($arg)+)
    };
}

/// Logged in to `ready` with "Forked" selected.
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
    app
}

/// The settings of `channel_id` open on Permissions.
fn open(mut app: App, channel_id: Snowflake) -> App {
    app.apply(CoreEvent::User(UserAction::Admin(
        AdminAction::OpenChannelSettings {
            channel_id,
            tab: Some(ChannelTab::Permissions),
        },
    )));
    assert_dbg!(
        app.admin
            .channel_settings
            .as_ref()
            .map(|settings| settings.tab),
        Some(ChannelTab::Permissions),
        "the Permissions tab opens"
    );
    app
}

fn owner_on(channel_id: Snowflake) -> App {
    open(logged_in(READY), channel_id)
}

fn moderator_on(channel_id: Snowflake) -> App {
    open(logged_in(MODERATOR_READY), channel_id)
}

/// The moderator variant with MANAGE_CHANNELS taken from Moderators: the tab opens (it
/// needs MANAGE_ROLES) and nothing in it can change.
fn view_only_on(channel_id: Snowflake) -> App {
    let mut app = logged_in(MODERATOR_READY);
    let frame: Value = serde_json::from_str(MODERATOR_READY).expect("READY");
    let mut role = frame["d"]["guilds"][0]["roles"]
        .as_array()
        .expect("roles")
        .iter()
        .find(|role| role["id"] == "1554245932155928576")
        .cloned()
        .expect("the Moderators role");
    let permissions: u64 = role["permissions"]
        .as_str()
        .and_then(|value| value.parse().ok())
        .expect("permissions");
    role["permissions"] = json!((permissions & !(1 << 4)).to_string());
    let update = json!({
        "op": 0,
        "t": "GUILD_ROLE_UPDATE",
        "d": {"guild_id": GUILD.to_string(), "role": role},
    });
    app.apply(CoreEvent::Gateway(dispatch(&update.to_string())));
    open(app, channel_id)
}

fn overwrite(action: OverwriteAction) -> UserAction {
    UserAction::Admin(AdminAction::Overwrite(action))
}

fn act(app: &mut App, action: OverwriteAction) {
    app.apply(CoreEvent::User(overwrite(action)));
}

fn perms(message: permissions::Message) -> Message {
    Message::Permissions(message)
}

fn screen<'a>(
    app: &'a App,
    state: &'a State,
    media: &'a media::State,
) -> flaxative_ui::Element<'a, Message> {
    let model = channel::model(app).expect("channel settings are open");
    channel::view_with(app, &model, state, media)
}

fn texts_of(app: &App, state: &State) -> Vec<String> {
    let media = media::State::default();
    let mut harness = Harness::sized(WINDOW);
    let mut frame = harness.frame(screen(app, state, &media));
    harness.texts(&mut frame)
}

fn placed_of(app: &App, state: &State) -> Vec<(String, Rectangle)> {
    let media = media::State::default();
    let mut harness = Harness::sized(WINDOW);
    let mut frame = harness.frame(screen(app, state, &media));
    harness.placed(&mut frame)
}

fn has(texts: &[String], wanted: &str) -> bool {
    texts.iter().any(|text| text == wanted)
}

/// The last text `label` on the screen (what floats is drawn last).
fn bounds_of(placed: &[(String, Rectangle)], label: &str) -> Rectangle {
    placed
        .iter()
        .rev()
        .find(|(text, _)| text == label)
        .map(|(_, bounds)| *bounds)
        .unwrap_or_else(|| panic!("no text {label:?} in {placed:?}"))
}

fn click_at(app: &App, state: &State, at: Point, button: mouse::Button) -> Vec<Message> {
    let media = media::State::default();
    let mut harness = Harness::sized(WINDOW);
    let mut frame = harness.frame(screen(app, state, &media));
    harness.click(&mut frame, at, button)
}

fn click(app: &App, state: &State, label: &str) -> Vec<Message> {
    let at = bounds_of(&placed_of(app, state), label).center();
    click_at(app, state, at, mouse::Button::Left)
}

/// What the store is told for `messages`, in order.
fn actions(app: &App, state: &mut State, messages: Vec<Message>) -> Vec<UserAction> {
    messages
        .into_iter()
        .flat_map(|message| channel::update_with(state, message, app))
        .collect()
}

fn model_of(app: &App) -> core_overwrites::OverwritesModel {
    core_overwrites::model(app).expect("the Permissions tab is open")
}

fn editor_of(app: &App) -> OverwriteEditorModel {
    model_of(app).editor.expect("an override is selected")
}

/// Every press along the row whose text is `title`, from its end to the page's end: what
/// each published.
fn clicks_along(app: &App, state: &State, title: &str) -> Vec<Message> {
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

/// Whether hovering the row whose text is `title` from its start to the page's end shows a
/// tooltip.
fn shows_tooltip_over(app: &App, state: &State, title: &str) -> bool {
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

/// The sidebar's texts after the channel's name, up to the header's title (or the
/// unsaved-changes bar in its place).
fn sidebar(texts: &[String], name: &str, title: &str) -> Vec<String> {
    let start = texts
        .iter()
        .position(|text| text == name)
        .expect("the sidebar title");
    texts[start + 1..]
        .iter()
        .take_while(|text| *text != title && *text != channel::UNSAVED_CHANGES)
        .filter(|text| !text.is_empty())
        .cloned()
        .collect()
}

#[test]
fn list_rows_and_selection() {
    let mut app = owner_on(ANNOUNCEMENTS);
    act(
        &mut app,
        OverwriteAction::Add(OverwriteTarget::Role(MODERATORS)),
    );
    act(&mut app, OverwriteAction::Add(OverwriteTarget::Member(ADA)));
    let mut state = State::default();
    let model = model_of(&app);
    let names: Vec<String> = model.list.iter().map(|row| row.name.clone()).collect();
    assert_eq!(names.first().map(String::as_str), Some("Moderators"));
    assert_eq!(names.last().map(String::as_str), Some("@everyone"));
    // The sidebar: "Back to settings", the title, "Add override", the overrides in the
    // store's order (roles, members, @everyone last).
    let texts = texts_of(&app, &state);
    let mut expected = vec![
        permissions::BACK_TO_SETTINGS.to_owned(),
        ACCESS_OVERRIDES.to_uppercase(),
        ADD_OVERRIDE.to_owned(),
    ];
    expected.extend(names.iter().cloned());
    assert_eq!(sidebar(&texts, "announcements", "Permissions"), expected);
    // The member just added is selected: the editor is theirs.
    assert!(
        has(&texts, &format!("Edit access for {}", names[1])),
        "{texts:?}"
    );
    // A click on a row selects it.
    let clicked = click(&app, &state, "Moderators");
    assert_dbg!(
        clicked,
        [perms(permissions::Message::Select(OverwriteTarget::Role(
            MODERATORS
        )))]
    );
    assert_dbg!(
        actions(&app, &mut state, clicked),
        [overwrite(OverwriteAction::Select(OverwriteTarget::Role(
            MODERATORS
        )))]
    );
    act(
        &mut app,
        OverwriteAction::Select(OverwriteTarget::Role(MODERATORS)),
    );
    assert!(has(&texts_of(&app, &state), "Edit access for Moderators"));
    // "Back to settings" shows the tabs with "Back to overrides" above them; that one
    // brings the list back.
    let back = click(&app, &state, permissions::BACK_TO_SETTINGS);
    assert!(actions(&app, &mut state, back).is_empty());
    let texts = texts_of(&app, &state);
    assert_eq!(
        sidebar(&texts, "announcements", channel::UNSAVED_CHANGES)
            .into_iter()
            .take(4)
            .collect::<Vec<_>>(),
        [
            permissions::BACK_TO_OVERRIDES,
            "Overview",
            "Permissions",
            "Invites"
        ]
    );
    assert!(!has(&texts, ADD_OVERRIDE));
    let back = click(&app, &state, permissions::BACK_TO_OVERRIDES);
    assert!(actions(&app, &mut state, back).is_empty());
    assert!(has(&texts_of(&app, &state), ADD_OVERRIDE));
}

#[test]
fn add_override_popout_search_and_pick() {
    let mut app = owner_on(GENERAL);
    let mut state = State::default();
    // "Add override" opens the popout under it: the store's popout with an empty search.
    let clicked = click(&app, &state, ADD_OVERRIDE);
    assert!(
        matches!(
            clicked.as_slice(),
            [Message::Permissions(permissions::Message::OpenAdd(_))]
        ),
        "{clicked:?}"
    );
    assert_dbg!(
        actions(&app, &mut state, clicked),
        [overwrite(OverwriteAction::SearchTargets(String::new()))]
    );
    act(&mut app, OverwriteAction::SearchTargets(String::new()));
    let adding = model_of(&app).adding.expect("the popout is open");
    // Roles by position, those with an override hidden (@everyone is always there), then
    // the members.
    let texts = texts_of(&app, &state);
    assert!(
        has(&texts, &core_overwrites::ROLES.to_uppercase()),
        "{texts:?}"
    );
    assert!(
        has(&texts, &core_overwrites::MEMBERS.to_uppercase()),
        "{texts:?}"
    );
    let roles: Vec<&str> = adding.roles.iter().map(|role| role.name.as_str()).collect();
    assert_eq!(roles, ["Admins", "Moderators", "Helpers", "Members"]);
    for role in &roles {
        assert!(has(&texts, role), "{role}: {texts:?}");
    }
    for member in &adding.members {
        assert!(has(&texts, &member.name), "{}: {texts:?}", member.name);
    }
    // A typed key is the popout's query.
    assert_dbg!(
        channel::update_with(
            &mut state.clone(),
            perms(permissions::Message::Add(add_override::Message::Search(
                "help".to_owned()
            ))),
            &app
        ),
        [overwrite(OverwriteAction::SearchTargets("help".to_owned()))]
    );
    // A row picks its role: a neutral override, selected; the popout closes.
    let picked = click(&app, &state, "Helpers");
    assert_dbg!(
        picked,
        [perms(permissions::Message::Add(
            add_override::Message::Pick(OverwriteTarget::Role(HELPERS))
        ))]
    );
    let mut picking = state.clone();
    assert_dbg!(
        actions(&app, &mut picking, picked),
        [overwrite(OverwriteAction::Add(OverwriteTarget::Role(
            HELPERS
        )))]
    );
    assert!(picking.permissions.add_anchor.is_none());
    // A click outside closes it.
    let mut closing = state.clone();
    assert_dbg!(
        channel::update_with(
            &mut closing,
            perms(permissions::Message::Add(add_override::Message::Close)),
            &app
        ),
        [UserAction::Admin(AdminAction::CloseModal)]
    );
    assert!(closing.permissions.add_anchor.is_none());
    // Escape closes it first.
    let mut escaping = state.clone();
    assert_dbg!(
        channel::escape_with(&mut escaping, &app),
        [UserAction::Admin(AdminAction::CloseModal)]
    );
    // Nothing matches: "No matches"; while the server is asked: "Searching...".
    act(&mut app, OverwriteAction::SearchTargets("zzzz".to_owned()));
    let adding = model_of(&app).adding.expect("the popout is open");
    assert!(adding.roles.is_empty() && adding.members.is_empty());
    let texts = texts_of(&app, &state);
    let expected = if adding.searching {
        add_override::SEARCHING
    } else {
        core_overwrites::NO_MATCHES
    };
    assert!(has(&texts, expected), "{texts:?}");
}

#[test]
fn tri_state_emits_set() {
    let app = owner_on(GENERAL);
    let mut state = State::default();
    let editor = editor_of(&app);
    assert_eq!(editor.target, OverwriteTarget::Role(GUILD));
    let row = editor.groups[0].rows[0].clone();
    assert!(row.disabled.is_none());
    // The three buttons at the row's end: Deny, Neutral, Allow.
    let published = clicks_along(&app, &state, row.title);
    let mut states = Vec::new();
    for message in &published {
        match message {
            Message::Permissions(permissions::Message::Set(permission, state)) => {
                assert_eq!(*permission, row.permission);
                if !states.contains(state) {
                    states.push(*state);
                }
            }
            other => panic!("{other:?}"),
        }
    }
    assert_eq!(states, [TriState::Deny, TriState::Neutral, TriState::Allow]);
    assert_dbg!(
        actions(
            &app,
            &mut state,
            vec![perms(permissions::Message::Set(
                row.permission,
                TriState::Allow
            ))]
        ),
        [overwrite(OverwriteAction::Set {
            permission: row.permission,
            state: TriState::Allow,
        })]
    );
    // The change shows at once.
    let mut app = app;
    act(
        &mut app,
        OverwriteAction::Set {
            permission: row.permission,
            state: TriState::Deny,
        },
    );
    assert_eq!(editor_of(&app).groups[0].rows[0].state, TriState::Deny);
}

#[test]
fn set_all_row() {
    let app = owner_on(GENERAL);
    let mut state = State::default();
    let texts = texts_of(&app, &state);
    assert!(has(&texts, SET_ALL_HINT), "{texts:?}");
    assert_eq!(editor_of(&app).set_all, Some(TriState::Neutral));
    let published = clicks_along(&app, &state, SET_ALL_HINT);
    let mut states = Vec::new();
    for message in &published {
        match message {
            Message::Permissions(permissions::Message::SetAll(state)) => {
                if !states.contains(state) {
                    states.push(*state);
                }
            }
            other => panic!("{other:?}"),
        }
    }
    assert_eq!(states, [TriState::Deny, TriState::Neutral, TriState::Allow]);
    assert_dbg!(
        actions(
            &app,
            &mut state,
            vec![perms(permissions::Message::SetAll(TriState::Deny))]
        ),
        [overwrite(OverwriteAction::SetAll(TriState::Deny))]
    );
}

#[test]
fn disabled_reason_tooltip() {
    let app = moderator_on(GENERAL);
    let mut state = State::default();
    let editor = editor_of(&app);
    let rows: Vec<_> = editor.groups.iter().flat_map(|group| &group.rows).collect();
    let lacking = rows
        .iter()
        .find(|row| row.disabled == Some(DisabledReason::CannotGrantWhatYouLack))
        .expect("a permission the moderator lacks");
    assert!(shows_tooltip_over(&app, &state, lacking.title));
    assert!(clicks_along(&app, &state, lacking.title).is_empty());
    assert!(
        channel::update_with(
            &mut state,
            perms(permissions::Message::Set(
                lacking.permission,
                TriState::Allow
            )),
            &app
        )
        .is_empty()
    );
    let free = rows
        .iter()
        .find(|row| row.disabled.is_none())
        .expect("a permission the moderator may set");
    assert!(!shows_tooltip_over(&app, &state, free.title));
    assert!(!clicks_along(&app, &state, free.title).is_empty());
}

#[test]
fn sync_banner_states() {
    // #general has its category's overrides (none): synced, no button.
    let app = owner_on(GENERAL);
    let mut state = State::default();
    let texts = texts_of(&app, &state);
    assert!(has(&texts, permissions::SYNCED), "{texts:?}");
    assert!(has(&texts, "Lobby"), "{texts:?}");
    assert!(!has(&texts, SYNC_WITH_CATEGORY));
    // #announcements denies @everyone a few things: not synced, with the button.
    let app = owner_on(ANNOUNCEMENTS);
    let texts = texts_of(&app, &state);
    assert!(has(&texts, permissions::NOT_SYNCED), "{texts:?}");
    let clicked = click(&app, &state, SYNC_WITH_CATEGORY);
    assert_dbg!(clicked, [perms(permissions::Message::Sync)]);
    assert_dbg!(
        actions(&app, &mut state, clicked),
        [overwrite(OverwriteAction::SyncWithCategory)]
    );
    // A category has no banner.
    let app = owner_on(LOBBY);
    let texts = texts_of(&app, &state);
    assert!(!has(&texts, permissions::SYNCED) && !has(&texts, permissions::NOT_SYNCED));
}

#[test]
fn remove_not_shown_for_everyone() {
    let mut app = owner_on(GENERAL);
    let mut state = State::default();
    // @everyone: no "Remove override", and its menu has no delete row.
    assert!(!has(&texts_of(&app, &state), REMOVE_OVERRIDE));
    let everyone = core_overwrites::row_menu(&app, OverwriteTarget::Role(GUILD));
    assert!(
        everyone
            .groups
            .iter()
            .flatten()
            .all(|item| item.label == "Copy role ID")
    );
    // A role's override: "Remove override" removes it.
    act(
        &mut app,
        OverwriteAction::Add(OverwriteTarget::Role(MODERATORS)),
    );
    let clicked = click(&app, &state, REMOVE_OVERRIDE);
    assert_dbg!(clicked, [perms(permissions::Message::Remove)]);
    assert_dbg!(
        actions(&app, &mut state, clicked),
        [overwrite(OverwriteAction::Remove(OverwriteTarget::Role(
            MODERATORS
        )))]
    );
    // A right press on its row opens its menu there; "Delete role" removes it.
    let at = bounds_of(&placed_of(&app, &state), "Moderators");
    let opened = click_at(&app, &state, at.center(), mouse::Button::Right);
    assert!(actions(&app, &mut state, opened).is_empty());
    assert_dbg!(
        state.permissions.menu.map(|(target, _)| target),
        Some(OverwriteTarget::Role(MODERATORS))
    );
    let menu = core_overwrites::row_menu(&app, OverwriteTarget::Role(MODERATORS));
    let index = menu
        .flatten()
        .iter()
        .position(|row| match row {
            flaxative_core::menus::MenuRow::Item(item) => item.label == DELETE_ROLE,
            flaxative_core::menus::MenuRow::Separator => false,
        })
        .expect("Delete role");
    assert_dbg!(
        channel::update_with(
            &mut state,
            perms(permissions::Message::MenuPick(index)),
            &app
        ),
        [overwrite(OverwriteAction::Remove(OverwriteTarget::Role(
            MODERATORS
        )))]
    );
    assert!(state.permissions.menu.is_none());
}

#[test]
fn view_only_disables_controls() {
    let app = view_only_on(GENERAL);
    let mut state = State::default();
    let model = model_of(&app);
    assert!(!model.can_edit);
    let texts = texts_of(&app, &state);
    assert!(has(&texts, ADD_OVERRIDE), "{texts:?}");
    // Nothing can be pressed: "Add override", the set-all row, the permission rows.
    assert!(click(&app, &state, ADD_OVERRIDE).is_empty());
    assert!(clicks_along(&app, &state, SET_ALL_HINT).is_empty());
    let editor = model.editor.expect("@everyone is selected");
    let row = &editor.groups[0].rows[0];
    assert_eq!(row.disabled, Some(DisabledReason::NeedManageChannels));
    assert!(clicks_along(&app, &state, row.title).is_empty());
    assert!(shows_tooltip_over(&app, &state, row.title));
    // And the screen sends nothing for them.
    for message in [
        permissions::Message::Set(row.permission, TriState::Allow),
        permissions::Message::SetAll(TriState::Allow),
        permissions::Message::OpenAdd(Rectangle::default()),
        permissions::Message::Sync,
    ] {
        assert!(
            channel::update_with(&mut state, perms(message.clone()), &app).is_empty(),
            "{message:?}"
        );
    }
    // The list still selects and the search still searches.
    assert_dbg!(
        channel::update_with(
            &mut state,
            perms(permissions::Message::Search("send".to_owned())),
            &app
        ),
        [overwrite(OverwriteAction::Search("send".to_owned()))]
    );
}
