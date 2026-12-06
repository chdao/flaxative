//! Drag to reorder channels and categories in the sidebar (Server administration plan,
//! Task 32; spec §3.8, §8). The store is the devserver `serveradmin` scenario's READY
//! (`fixtures/gateway/serveradmin_ready.json`): the user owns "Forked", whose channels are
//!
//! ```text
//! Lobby:        general, announcements, releases, ideas, gallery, Docs, Hangout, Small room
//! Quiet corner: off-topic
//! Archive:      old-news (collapsed)
//! ```
//!
//! The gestures are synthetic pointer events through the headless harness on the whole main
//! screen; the drop targets are the original's (`ChannelItem.tsx`,
//! `ChannelReorderStateMachine.ts` `selectChannelReorderResolution`, the top
//! `NullSpaceDropIndicator.tsx`).

use flaxative_core::admin::{AdminAction, ChannelMove, MoveTarget};
use flaxative_core::{ApiResult, App, CoreConfig, CoreEvent, UserAction};
use flaxative_ui::Local;
use flaxative_ui::screens::main::{self, Message, menus};
use fluxer_proto::{GatewayEvent, Snowflake};
use iced::{Event, Point, Rectangle, Size, mouse};
use secrecy::SecretString;
use serde_json::{Value, json};
use url::Url;

mod headless;
use headless::Harness;

/// A window tall enough for the whole channel list of the scenario.
const TALL: Size = Size::new(900.0, 900.0);

const WELL_KNOWN: &str = include_str!("../../../fixtures/rest/well_known.json");
const LOGIN_OK: &str = include_str!("../../../fixtures/rest/login_ok.json");
const SERVERADMIN_READY: &str = include_str!("../../../fixtures/gateway/serveradmin_ready.json");

const GUILD: Snowflake = Snowflake(1_554_245_914_976_059_392);
const LOBBY: Snowflake = Snowflake(1_554_245_919_271_026_688);
const QUIET_CORNER: Snowflake = Snowflake(1_554_245_919_271_026_689);
const ARCHIVE: Snowflake = Snowflake(1_554_245_919_271_026_690);
const GENERAL: Snowflake = Snowflake(1_554_245_923_565_993_984);
const ANNOUNCEMENTS: Snowflake = Snowflake(1_554_245_923_565_993_987);
const OFF_TOPIC: Snowflake = Snowflake(1_554_245_923_565_993_995);
/// The user's role ("Moderators"), which holds MANAGE_CHANNELS in the scenario.
const MODERATORS: &str = "1554245932155928576";
/// `Permissions::MANAGE_CHANNELS`.
const MANAGE_CHANNELS: u64 = 1 << 4;
/// `Permissions::CONNECT`.
const CONNECT: u64 = 1 << 20;

fn dispatch(frame: &Value) -> GatewayEvent {
    let name = frame["t"].as_str().expect("dispatch name");
    GatewayEvent::from_dispatch(name, frame["d"].clone()).expect("typed dispatch")
}

/// Logged in to the `serveradmin` READY with "Forked" open on #general: as its owner, or
/// (`manage_channels == false`) as a member whose role lacks MANAGE_CHANNELS and who does
/// not own it.
fn serveradmin_app(manage_channels: bool) -> App {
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
    let mut ready: Value = serde_json::from_str(SERVERADMIN_READY).expect("serveradmin READY");
    if !manage_channels {
        let guild = &mut ready["d"]["guilds"][0];
        guild["properties"]["owner_id"] = json!("1554240000000000002");
        for role in guild["roles"].as_array_mut().expect("roles") {
            if role["id"] == MODERATORS || role["id"] == GUILD.to_string() {
                let permissions: u64 = role["permissions"]
                    .as_str()
                    .and_then(|p| p.parse().ok())
                    .expect("decimal-string permissions");
                // Connecting stays allowed, so the voice channels are drawn as the owner's.
                let permissions = (permissions & !MANAGE_CHANNELS) | CONNECT;
                role["permissions"] = json!(permissions.to_string());
            }
        }
    }
    app.apply(CoreEvent::Gateway(dispatch(&ready)));
    app.apply(CoreEvent::User(UserAction::SelectGuild(Some(GUILD))));
    app.apply(CoreEvent::User(UserAction::SelectChannel(GENERAL)));
    app
}

/// Where `label` is drawn in the sidebar (the first text with exactly that content).
fn label(
    harness: &mut Harness,
    frame: &mut headless::Frame<'_, Message>,
    label: &str,
) -> Rectangle {
    harness
        .placed_texts(frame)
        .into_iter()
        .find(|(text, _)| text == label)
        .unwrap_or_else(|| panic!("{label:?} is drawn"))
        .1
}

fn press() -> Event {
    Event::Mouse(mouse::Event::ButtonPressed(mouse::Button::Left))
}

fn release() -> Event {
    Event::Mouse(mouse::Event::ButtonReleased(mouse::Button::Left))
}

fn moved(position: Point) -> Event {
    Event::Mouse(mouse::Event::CursorMoved { position })
}

/// Presses on `from`, moves past the drag threshold, on to `to`, and releases there;
/// returns what the screen published.
fn drag(app: &App, from: Point, to: Point) -> Vec<Message> {
    let model = main::model(app);
    let local = Local::default();
    let mut harness = Harness::sized(TALL);
    let mut frame = harness.frame(main::view(&model, &main::RailModel::solo(app), &local, app));
    let mut published = harness.event(&mut frame, from, &press());
    let start = Point::new(from.x + 2.0, from.y + 12.0);
    for point in [start, to] {
        published.extend(harness.event(&mut frame, point, &moved(point)));
    }
    published.extend(harness.event(&mut frame, to, &release()));
    without_row_hover(published)
}

/// What was published, without the rows reporting the pointer (the 220 ms hover preload,
/// #1259, tested in `dm_preview_preload.rs`): the pointer's first event over a row says it
/// entered.
fn without_row_hover(published: Vec<Message>) -> Vec<Message> {
    published
        .into_iter()
        .filter(|message| !matches!(message, Message::ChannelRowHover { .. }))
        .collect()
}

/// The middle of `rect`.
fn middle(rect: Rectangle) -> Point {
    rect.center()
}

/// Where the labels are drawn, from a frame of `app`'s main screen.
fn labels(app: &App, names: &[&str]) -> Vec<Rectangle> {
    let model = main::model(app);
    let local = Local::default();
    let mut harness = Harness::sized(TALL);
    let mut frame = harness.frame(main::view(&model, &main::RailModel::solo(app), &local, app));
    names
        .iter()
        .map(|name| label(&mut harness, &mut frame, name))
        .collect()
}

fn moved_to(channel: Snowflake, target: MoveTarget) -> Vec<Message> {
    vec![Message::MoveChannel(ChannelMove { channel, target })]
}

// A channel row (`.channelItemCore`) is 32 px high around its 20 px label: 6 px above and
// below it. A category row is 42 px: 16 px above its label, 6 below.

/// In the upper half of the channel row whose label is `rect`.
fn upper(rect: Rectangle) -> Point {
    Point::new(rect.center_x(), rect.y + 1.0)
}

/// In the lower half of the channel row whose label is `rect`.
fn lower(rect: Rectangle) -> Point {
    Point::new(rect.center_x(), rect.y + rect.height - 1.0)
}

/// In the top quarter of the category row whose label is `rect`.
fn category_top(rect: Rectangle) -> Point {
    Point::new(rect.center_x(), rect.y - 10.0)
}

/// In the bottom quarter of the category row whose label is `rect`.
fn category_bottom(rect: Rectangle) -> Point {
    Point::new(rect.center_x(), rect.y + rect.height + 4.0)
}

#[test]
fn not_draggable_without_permission_is_pixel_identical() {
    // At rest the sidebar of a user who may drag is drawn exactly as the one of a user who
    // may not (the existing sidebar goldens, whose user owns the guild, stay as they were).
    let owner = serveradmin_app(true);
    let member = serveradmin_app(false);
    assert!(flaxative_core::admin::reorder::draggable(&owner, GENERAL));
    assert!(!flaxative_core::admin::reorder::draggable(&member, GENERAL));
    let draw = |app: &App, name: &str| {
        let model = main::model(app);
        let local = Local::default();
        let mut harness = Harness::new();
        let frame = harness.frame(main::view(&model, &main::RailModel::solo(app), &local, app));
        let width = f32::from(model.sidebar.width) + 72.0;
        let pixels = harness.draw(&frame, Point::new(800.0, 590.0), name);
        // The guild rail and the sidebar.
        pixels
            .chunks(4 * headless::SIZE.width as usize)
            .flat_map(|row| row[..4 * width as usize].to_vec())
            .collect::<Vec<u8>>()
    };
    assert!(
        draw(&owner, "sidebar_reorder_owner") == draw(&member, "sidebar_reorder_member"),
        "the sidebars differ"
    );

    // Without the permission a press and a move start nothing: no drop is published.
    let [general, off_topic] = labels(&member, &["general", "off-topic"])[..] else {
        unreachable!()
    };
    assert_eq!(drag(&member, middle(off_topic), upper(general)), []);
}

#[test]
fn drop_before_after_emits_move() {
    let app = serveradmin_app(true);
    let [general, announcements, off_topic] =
        labels(&app, &["general", "announcements", "off-topic"])[..]
    else {
        unreachable!()
    };
    assert_eq!(
        drag(&app, middle(off_topic), upper(general)),
        moved_to(OFF_TOPIC, MoveTarget::Before(GENERAL))
    );
    assert_eq!(
        drag(&app, middle(general), lower(announcements)),
        moved_to(GENERAL, MoveTarget::After(ANNOUNCEMENTS))
    );
    // A channel over the top quarter of a category goes before it, out of any category
    // (`selectChannelReorderResolution`: `before`, the category's parent).
    let [quiet] = labels(&app, &["Quiet corner"])[..] else {
        unreachable!()
    };
    assert_eq!(
        drag(&app, middle(general), category_top(quiet)),
        moved_to(GENERAL, MoveTarget::Before(QUIET_CORNER))
    );

    // What the screen publishes is the store's `AdminAction::MoveChannel`.
    let message = Message::MoveChannel(ChannelMove {
        channel: OFF_TOPIC,
        target: MoveTarget::Before(GENERAL),
    });
    assert_eq!(
        format!("{:?}", message.into_action()),
        format!(
            "{:?}",
            Some(UserAction::Admin(AdminAction::MoveChannel(ChannelMove {
                channel: OFF_TOPIC,
                target: MoveTarget::Before(GENERAL),
            })))
        )
    );
}

#[test]
fn drop_onto_category() {
    let app = serveradmin_app(true);
    let [general, archive] = labels(&app, &["general", "Archive"])[..] else {
        unreachable!()
    };
    // The middle of the header, and its lower part (`inside` for a channel).
    assert_eq!(
        drag(&app, middle(general), middle(archive)),
        moved_to(GENERAL, MoveTarget::IntoCategory(ARCHIVE))
    );
    assert_eq!(
        drag(&app, middle(general), category_bottom(archive)),
        moved_to(GENERAL, MoveTarget::IntoCategory(ARCHIVE))
    );
}

#[test]
fn drop_in_null_space() {
    let app = serveradmin_app(true);
    let [off_topic, lobby] = labels(&app, &["off-topic", "Lobby"])[..] else {
        unreachable!()
    };
    // The 7 px above the first category's row (its label is 16 px below the row's top).
    for y in [lobby.y - 16.0 - 2.0, lobby.y - 16.0 - 6.0] {
        assert_eq!(
            drag(&app, middle(off_topic), Point::new(lobby.center_x(), y)),
            moved_to(OFF_TOPIC, MoveTarget::NoCategory),
            "at {y}"
        );
    }
}

#[test]
fn category_drag_only_among_categories() {
    let app = serveradmin_app(true);
    let [general, quiet, archive, voice_row] =
        labels(&app, &["general", "Quiet corner", "Archive", "Hangout"])[..]
    else {
        unreachable!()
    };
    // Among categories: before or after one.
    assert_eq!(
        drag(&app, middle(archive), category_top(quiet)),
        moved_to(ARCHIVE, MoveTarget::Before(QUIET_CORNER))
    );
    assert_eq!(
        drag(
            &app,
            middle(archive),
            category_bottom(general_category(&app))
        ),
        moved_to(ARCHIVE, MoveTarget::After(LOBBY))
    );
    // Never into a category, nor among a category's channels.
    assert_eq!(drag(&app, middle(archive), middle(quiet)), []);
    assert_eq!(drag(&app, middle(archive), upper(general)), []);
    assert_eq!(drag(&app, middle(archive), lower(voice_row)), []);
}

/// The label of the Lobby category.
fn general_category(app: &App) -> Rectangle {
    labels(app, &["Lobby"])[0]
}

#[test]
fn click_and_right_click_still_work() {
    let app = serveradmin_app(true);
    let model = main::model(&app);
    let local = Local::default();
    let mut harness = Harness::sized(TALL);
    let mut frame = harness.frame(main::view(
        &model,
        &main::RailModel::solo(&app),
        &local,
        &app,
    ));
    let announcements = label(&mut harness, &mut frame, "announcements");
    let archive = label(&mut harness, &mut frame, "Archive");

    // A click without a move is the row's own click.
    assert_eq!(
        harness.click(&mut frame, middle(announcements), mouse::Button::Left),
        [Message::SelectChannel(ANNOUNCEMENTS)]
    );
    assert_eq!(
        harness.click(&mut frame, middle(archive), mouse::Button::Left),
        [Message::ToggleCategory(ARCHIVE)]
    );
    // A tremble within the threshold is still a click.
    let start = middle(announcements);
    let mut published = harness.event(&mut frame, start, &press());
    let tremble = Point::new(start.x + 3.0, start.y + 2.0);
    published.extend(harness.event(&mut frame, tremble, &moved(tremble)));
    published.extend(harness.event(&mut frame, tremble, &release()));
    assert_eq!(
        without_row_hover(published),
        [Message::SelectChannel(ANNOUNCEMENTS)]
    );

    // A right press opens the row's menu.
    let right = |harness: &mut Harness, frame: &mut headless::Frame<'_, Message>, at: Point| {
        without_row_hover(harness.event(
            frame,
            at,
            &Event::Mouse(mouse::Event::ButtonPressed(mouse::Button::Right)),
        ))
    };
    assert!(matches!(
        right(&mut harness, &mut frame, middle(announcements))[..],
        [Message::Menus(menus::Message::Open {
            target: menus::Target::Channel(ANNOUNCEMENTS),
            ..
        })]
    ));
    assert!(matches!(
        right(&mut harness, &mut frame, middle(archive))[..],
        [Message::Menus(menus::Message::Open {
            target: menus::Target::Category(ARCHIVE),
            ..
        })]
    ));
}
