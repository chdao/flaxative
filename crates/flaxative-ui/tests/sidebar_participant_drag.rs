//! Drag a voice participant of the sidebar onto another voice channel to move them there
//! (#1555; `VoiceParticipantItem.tsx` `useDrag`, `ChannelItem.tsx:346-370`). The store is the
//! devserver `serveradmin` scenario's READY (`fixtures/gateway/serveradmin_ready.json`): the
//! user owns "Forked"; Grace and Linus are in the voice channel "Small room", nobody in
//! "Hangout":
//!
//! ```text
//! Lobby:        general, announcements, releases, ideas, gallery, Docs, Hangout, Small room
//! Quiet corner: off-topic
//! Archive:      old-news (collapsed)
//! ```
//!
//! The gestures are synthetic pointer events through the headless harness on the whole main
//! screen. A drop asks for what the participant menu's "Move to…" asks for.

use flaxative_core::admin::{ChannelMove, MoveTarget};
use flaxative_core::{ApiResult, App, CoreConfig, CoreEvent, UserAction};
use flaxative_ui::Local;
use flaxative_ui::screens::main::{self, Message, participant_menu};
use fluxer_proto::{GatewayEvent, Permissions, Snowflake};
use iced::{Event, Point, Size, mouse};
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
const GENERAL: Snowflake = Snowflake(1_554_245_923_565_993_984);
const ANNOUNCEMENTS: Snowflake = Snowflake(1_554_245_923_565_993_987);
const HANGOUT: Snowflake = Snowflake(1_554_245_923_565_993_994);
const SMALL_ROOM: Snowflake = Snowflake(1_554_245_923_565_993_997);
const CHARLIE: Snowflake = Snowflake(1_554_240_000_000_000_001);
const GRACE: Snowflake = Snowflake(1_554_240_000_000_000_004);
/// Grace's connection in "Small room".
const GRACES: &str = "small-room-grace";
/// The user's role ("Moderators") and `@everyone`.
const MODERATORS: &str = "1554245932155928576";

fn dispatch(frame: &Value) -> GatewayEvent {
    let name = frame["t"].as_str().expect("dispatch name");
    GatewayEvent::from_dispatch(name, frame["d"].clone()).expect("typed dispatch")
}

/// Logged in to the `serveradmin` READY with "Forked" open on #general: as its owner, or
/// (`move_members == false`) as a member whose roles lack MOVE_MEMBERS and who does not own
/// it (MANAGE_CHANNELS taken too, so nothing of the list is dragged).
fn serveradmin_app(move_members: bool) -> App {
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
    if !move_members {
        let guild = &mut ready["d"]["guilds"][0];
        guild["properties"]["owner_id"] = json!("1554240000000000002");
        for role in guild["roles"].as_array_mut().expect("roles") {
            if role["id"] == MODERATORS || role["id"] == GUILD.to_string() {
                let permissions: u64 = role["permissions"]
                    .as_str()
                    .and_then(|p| p.parse().ok())
                    .expect("decimal-string permissions");
                let taken = Permissions::MOVE_MEMBERS.bits()
                    | Permissions::MANAGE_CHANNELS.bits()
                    | Permissions::ADMINISTRATOR.bits();
                let permissions = (permissions & !taken) | Permissions::CONNECT.bits();
                role["permissions"] = json!(permissions.to_string());
            }
        }
    }
    app.apply(CoreEvent::Gateway(dispatch(&ready)));
    app.apply(CoreEvent::User(UserAction::SelectGuild(Some(GUILD))));
    app.apply(CoreEvent::User(UserAction::SelectChannel(GENERAL)));
    app
}

/// Puts the user in "Small room" too, from another client (this one is in no call).
fn charlie_in_small_room(app: &mut App) {
    let state = json!({
        "guild_id": GUILD.to_string(),
        "channel_id": SMALL_ROOM.to_string(),
        "user_id": CHARLIE.to_string(),
        "connection_id": "small-room-charlie",
        "is_mobile": false,
        "mute": false,
        "deaf": false,
        "self_mute": false,
        "self_deaf": false,
        "self_video": false,
        "self_stream": false,
        "suppress": false,
    });
    let event = GatewayEvent::from_dispatch("VOICE_STATE_UPDATE", state).expect("a voice state");
    app.apply(CoreEvent::Gateway(event));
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

/// What was published, without the rows reporting the pointer (the hover preload, #1259,
/// and the voice rows' hover).
fn without_hover(published: Vec<Message>) -> Vec<Message> {
    published
        .into_iter()
        .filter(|message| {
            !matches!(
                message,
                Message::ChannelRowHover { .. }
                    | Message::Hover(_)
                    | Message::Unhover(_)
                    | Message::VoiceGameInView { .. }
                    | Message::HoverProfile { .. }
            )
        })
        .collect()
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
    without_hover(published)
}

/// The middle of where the labels are drawn, from a frame of `app`'s main screen.
fn labels(app: &App, names: &[&str]) -> Vec<Point> {
    let model = main::model(app);
    let local = Local::default();
    let mut harness = Harness::sized(TALL);
    let mut frame = harness.frame(main::view(&model, &main::RailModel::solo(app), &local, app));
    let placed = harness.placed_texts(&mut frame);
    names
        .iter()
        .map(|name| {
            placed
                .iter()
                .find(|(text, _)| text == name)
                .unwrap_or_else(|| panic!("{name:?} is drawn: {placed:?}"))
                .1
                .center()
        })
        .collect()
}

fn dropped(user_id: Snowflake, from: Snowflake, to: Snowflake) -> Vec<Message> {
    vec![Message::DropParticipant { user_id, from, to }]
}

/// What `main::update` asks the store for on `message`.
fn told(app: &App, message: Message) -> Vec<String> {
    let mut local = Local::default();
    main::update(&mut local, message, app)
        .into_iter()
        .map(|action| format!("{action:?}"))
        .collect()
}

#[test]
fn drag_onto_voice_channel_moves_the_participant() {
    let app = serveradmin_app(true);
    let [grace, hangout] = labels(&app, &["Grace H.", "Hangout"])[..] else {
        unreachable!()
    };
    assert_eq!(
        drag(&app, grace, hangout),
        dropped(GRACE, SMALL_ROOM, HANGOUT)
    );
    // Anywhere on the channel's row: its upper and lower edges too.
    for dy in [-9.0, 9.0] {
        assert_eq!(
            drag(&app, grace, Point::new(hangout.x, hangout.y + dy)),
            dropped(GRACE, SMALL_ROOM, HANGOUT),
            "at {dy}"
        );
    }

    // The drop asks for exactly what "Move to…" Hangout in Grace's menu asks for.
    let moved = told(
        &app,
        Message::DropParticipant {
            user_id: GRACE,
            from: SMALL_ROOM,
            to: HANGOUT,
        },
    );
    assert_eq!(
        moved,
        [format!(
            "MoveUser {{ guild_id: {GUILD:?}, user_id: {GRACE:?}, connection_id: \
             Some(\"{GRACES}\"), channel_id: {HANGOUT:?} }}"
        )]
    );
    let mut local = Local::default();
    main::update(
        &mut local,
        Message::OpenParticipantMenu {
            user_id: GRACE,
            connection_id: Some(GRACES.to_owned()),
            position: Point::new(120.0, 80.0),
        },
        &app,
    );
    let from_menu: Vec<String> = main::update(
        &mut local,
        Message::ParticipantMenu(participant_menu::Message::MoveTo(HANGOUT)),
        &app,
    )
    .into_iter()
    .map(|action| format!("{action:?}"))
    .collect();
    assert_eq!(moved, from_menu);
}

#[test]
fn drop_on_same_channel_or_text_channel_does_nothing() {
    let app = serveradmin_app(true);
    let [grace, small_room, general, off_topic, lobby] = labels(
        &app,
        &["Grace H.", "Small room", "general", "off-topic", "Lobby"],
    )[..] else {
        unreachable!()
    };
    // Its own channel, a text channel, a category, another participant: nothing.
    for to in [small_room, general, off_topic, lobby] {
        assert_eq!(drag(&app, grace, to), [], "onto {to:?}");
    }
    let [linus] = labels(&app, &["Linus"])[..] else {
        unreachable!()
    };
    assert_eq!(drag(&app, grace, linus), []);

    // What the store would be told of such a drop, were it sent: nothing.
    assert_eq!(
        told(
            &app,
            Message::DropParticipant {
                user_id: GRACE,
                from: SMALL_ROOM,
                to: SMALL_ROOM,
            }
        ),
        Vec::<String>::new()
    );
    assert_eq!(
        told(
            &app,
            Message::DropParticipant {
                user_id: GRACE,
                from: SMALL_ROOM,
                to: GENERAL,
            }
        ),
        Vec::<String>::new()
    );
}

#[test]
fn without_move_members_nothing_is_dragged() {
    let app = serveradmin_app(false);
    assert!(!participant_menu::can_drag(&app, SMALL_ROOM));
    let [grace, hangout] = labels(&app, &["Grace H.", "Hangout"])[..] else {
        unreachable!()
    };
    // The press opens Grace's profile, as it did before (a row nobody may drag); no drop.
    let published = drag(&app, grace, hangout);
    assert!(
        published
            .iter()
            .all(|message| matches!(message, Message::OpenProfile { .. })),
        "{published:?}"
    );
    assert_eq!(
        told(
            &app,
            Message::DropParticipant {
                user_id: GRACE,
                from: SMALL_ROOM,
                to: HANGOUT,
            }
        ),
        Vec::<String>::new()
    );
}

#[test]
fn own_row_joins_the_channel_it_is_dropped_on() {
    // The original connects to the channel one's own row is dropped on.
    let mut app = serveradmin_app(true);
    charlie_in_small_room(&mut app);
    let [charlie, hangout] = labels(&app, &["Charlie", "Hangout"])[..] else {
        unreachable!()
    };
    assert_eq!(
        drag(&app, charlie, hangout),
        dropped(CHARLIE, SMALL_ROOM, HANGOUT)
    );
    assert_eq!(
        told(
            &app,
            Message::DropParticipant {
                user_id: CHARLIE,
                from: SMALL_ROOM,
                to: HANGOUT,
            }
        ),
        [format!(
            "JoinVoice {{ guild_id: Some({GUILD:?}), channel_id: {HANGOUT:?} }}"
        )]
    );
}

#[test]
fn click_and_right_click_on_a_participant_still_work() {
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
    let grace = harness
        .placed_texts(&mut frame)
        .into_iter()
        .find(|(text, _)| text == "Grace H.")
        .expect("Grace's row")
        .1
        .center();

    // A click without a move opens the profile (on the release now).
    let clicked = without_hover(harness.click(&mut frame, grace, mouse::Button::Left));
    assert!(
        matches!(
            clicked[..],
            [Message::OpenProfile {
                user_id: GRACE,
                guild_id: Some(GUILD),
                ..
            }]
        ),
        "{clicked:?}"
    );
    // A tremble within the threshold is still a click.
    let mut published = harness.event(&mut frame, grace, &press());
    let tremble = Point::new(grace.x + 3.0, grace.y + 2.0);
    published.extend(harness.event(&mut frame, tremble, &moved(tremble)));
    published.extend(harness.event(&mut frame, tremble, &release()));
    let published = without_hover(published);
    assert!(
        matches!(published[..], [Message::OpenProfile { user_id: GRACE, .. }]),
        "{published:?}"
    );
    // A right press opens the participant menu.
    let right = without_hover(harness.event(
        &mut frame,
        grace,
        &Event::Mouse(mouse::Event::ButtonPressed(mouse::Button::Right)),
    ));
    assert!(
        right.iter().any(|message| matches!(
            message,
            Message::OpenParticipantMenu {
                user_id: GRACE,
                connection_id: Some(connection),
                ..
            } if connection == GRACES
        )),
        "{right:?}"
    );
}

#[test]
fn channel_drag_is_unaffected() {
    let app = serveradmin_app(true);
    let [general, announcements, hangout, small_room, grace] = labels(
        &app,
        &[
            "general",
            "announcements",
            "Hangout",
            "Small room",
            "Grace H.",
        ],
    )[..] else {
        unreachable!()
    };
    let upper = |label: Point| Point::new(label.x, label.y - 9.0);
    // A channel among channels, as before.
    assert_eq!(
        drag(
            &app,
            general,
            Point::new(announcements.x, announcements.y + 9.0)
        ),
        [Message::MoveChannel(ChannelMove {
            channel: GENERAL,
            target: MoveTarget::After(ANNOUNCEMENTS),
        })]
    );
    // A voice channel onto another's upper half goes before it, not onto it.
    assert_eq!(
        drag(&app, small_room, upper(hangout)),
        [Message::MoveChannel(ChannelMove {
            channel: SMALL_ROOM,
            target: MoveTarget::Before(HANGOUT),
        })]
    );
    // A participant's row takes no channel.
    assert_eq!(drag(&app, general, grace), []);
}

#[test]
fn rows_are_pixel_identical_with_and_without_the_permission() {
    // At rest the sidebar of a user who may move members is drawn exactly as the one of a
    // user who may not: the participants' rows are where the one list put them.
    let owner = serveradmin_app(true);
    let member = serveradmin_app(false);
    let draw = |app: &App, name: &str| {
        let model = main::model(app);
        let local = Local::default();
        let mut harness = Harness::new();
        let frame = harness.frame(main::view(&model, &main::RailModel::solo(app), &local, app));
        let width = f32::from(model.sidebar.width) + 72.0;
        let pixels = harness.draw(&frame, Point::new(800.0, 590.0), name);
        pixels
            .chunks(4 * headless::SIZE.width as usize)
            .flat_map(|row| row[..4 * width as usize].to_vec())
            .collect::<Vec<u8>>()
    };
    assert!(
        draw(&owner, "participant_drag_owner") == draw(&member, "participant_drag_member"),
        "the sidebars differ"
    );
}
