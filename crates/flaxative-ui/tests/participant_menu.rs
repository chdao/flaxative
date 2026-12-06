//! The voice participant context menu (Voice plan, Task 20): its items for another user and
//! for oneself in the original's order, the moderation items gated by MUTE_MEMBERS,
//! DEAFEN_MEMBERS and MOVE_MEMBERS, and the user volume slider. The store is driven through
//! `App::apply` with the fixtures; the widgets run through iced's widget protocol with the
//! software renderer.
//!
//! The slider's detent is also a unit test of `widgets::slider`, which runs everywhere.

use flaxative_core::voice::VoiceEvent;
use flaxative_core::{App, CoreEvent, UserAction};
use flaxative_ui::Local;
use flaxative_ui::screens::main::participant_menu::{self, Entry};
use flaxative_ui::screens::main::{self, Message};
use flaxative_ui::widgets::slider;
use fluxer_proto::{GatewayEvent, Permissions, Snowflake};
use iced::widget::space;
use iced::{Point, mouse};
use serde_json::{Value, json};

mod common;
mod headless;
use common::{ADA, CHARLIE, GUILD, HANGOUT, app_with_history, user, voice_state, voice_update};
use headless::Harness;

/// The connection id of `fixtures/gateway/voice_server_update.json`.
const MINE: &str = "amber-kestrel";
const ADAS: &str = "brisk-marten";
/// A second voice channel, created by the tests that need somewhere to move people to.
const LOUNGE: Snowflake = Snowflake(1_554_245_927_860_961_299);
/// Where the menu opens.
const AT: Point = Point::new(120.0, 80.0);

/// In #Hangout with Ada: joined, the server answered, the room is up.
fn in_call() -> App {
    let mut app = app_with_history(Vec::new());
    user(
        &mut app,
        UserAction::JoinVoice {
            guild_id: Some(GUILD),
            channel_id: HANGOUT,
        },
    );
    let frame: Value = serde_json::from_str(include_str!(
        "../../../fixtures/gateway/voice_server_update.json"
    ))
    .expect("fixture frame");
    let event = GatewayEvent::from_dispatch("VOICE_SERVER_UPDATE", frame["d"].clone())
        .expect("a voice server update");
    app.apply(CoreEvent::Gateway(event));
    app.apply(CoreEvent::Voice(VoiceEvent::Connected));
    voice_update(&mut app, voice_state(CHARLIE, MINE));
    voice_update(&mut app, voice_state(ADA, ADAS));
    app
}

/// Adds the voice channel [`LOUNGE`] to the guild.
fn add_lounge(app: &mut App) {
    let channel = json!({
        "id": LOUNGE.to_string(),
        "guild_id": GUILD.to_string(),
        "name": "Lounge",
        "type": 2,
        "position": 9,
    });
    let event = GatewayEvent::from_dispatch("CHANNEL_CREATE", channel).expect("a channel");
    app.apply(CoreEvent::Gateway(event));
}

/// Makes Charlie a plain member of the guild (Ada owns it) whose `@everyone` role holds
/// exactly `permissions`.
fn plain_member(app: &mut App, permissions: Permissions) {
    let record = app.guilds.by_id.get_mut(&GUILD).expect("the guild");
    record.guild.owner_id = Snowflake(ADA);
    record.roles.get_mut(&GUILD).expect("@everyone").permissions = permissions;
    if let Some(member) = record.members.get_mut(&Snowflake(CHARLIE)) {
        member.roles.clear();
    }
}

fn labels(app: &App, user_id: u64, connection: Option<&str>) -> Vec<&'static str> {
    participant_menu::model(app, Snowflake(user_id), connection).labels()
}

fn state(user_id: u64, connection: Option<&str>) -> participant_menu::State {
    participant_menu::State {
        user_id: Snowflake(user_id),
        connection_id: connection.map(str::to_owned),
        position: AT,
        submenu: None,
        surface: participant_menu::Surface::List,
    }
}

#[test]
fn menu_items_for_other_user() {
    let mut app = in_call();
    // The owner may do everything; there is no other voice channel to move Ada to.
    assert_eq!(
        labels(&app, ADA, Some(ADAS)),
        [
            // #general takes messages: "Mention" and "Message" first (#476).
            "View profile",
            "Mention",
            "Message",
            "Start voice call",
            "Add note",
            "User volume",
            "Mute",
            "Entrance sound",
            "Mute soundboard",
            // The member administration rows (Server administration 20).
            "Change friend nickname",
            "Change nickname",
            "Remove friend",
            "Block",
            "Community mute",
            "Community deafen",
            "Disconnect device",
            "Timeout",
            "Kick member",
            "Ban member",
            "Copy user ID",
        ]
    );

    // With another voice channel, "Move to…" comes between the local controls and the
    // moderation, and lists it.
    add_lounge(&mut app);
    let model = participant_menu::model(&app, Snowflake(ADA), Some(ADAS));
    assert_eq!(
        model.labels(),
        [
            // #general takes messages: "Mention" and "Message" first (#476).
            "View profile",
            "Mention",
            "Message",
            "Start voice call",
            "Add note",
            "User volume",
            "Mute",
            "Entrance sound",
            "Mute soundboard",
            "Change friend nickname",
            "Change nickname",
            "Remove friend",
            "Block",
            "Move to…",
            "Community mute",
            "Community deafen",
            "Disconnect device",
            "Timeout",
            "Kick member",
            "Ban member",
            "Copy user ID",
        ]
    );
    let channels = model
        .groups
        .iter()
        .flatten()
        .find_map(|entry| match entry {
            Entry::MoveTo(channels) => Some(channels.clone()),
            _ => None,
        })
        .expect("a move submenu");
    assert_eq!(channels, [(LOUNGE, "Lounge".to_owned())]);

    // The checkboxes show the store: Ada muted locally, then server-muted.
    user(
        &mut app,
        UserAction::SetLocalMute {
            user_id: Snowflake(ADA),
            muted: true,
        },
    );
    let mut muted = voice_state(ADA, ADAS);
    muted["mute"] = json!(true);
    voice_update(&mut app, muted);
    let model = participant_menu::model(&app, Snowflake(ADA), Some(ADAS));
    let entries: Vec<&Entry> = model.groups.iter().flatten().collect();
    assert!(entries.contains(&&Entry::MutePlayback(true)), "{entries:?}");
    assert!(
        entries.contains(&&Entry::CommunityMute(true)),
        "{entries:?}"
    );
    assert!(
        entries.contains(&&Entry::CommunityDeafen(false)),
        "{entries:?}"
    );

    // What the moderation items tell the store.
    let mut local = Local::default();
    main::update(
        &mut local,
        Message::OpenParticipantMenu {
            user_id: Snowflake(ADA),
            connection_id: Some(ADAS.to_owned()),
            position: AT,
        },
        &app,
    );
    let told = |local: &mut Local, message: participant_menu::Message| -> Vec<String> {
        main::update(local, Message::ParticipantMenu(message), &app)
            .into_iter()
            .map(|action| format!("{action:?}"))
            .collect()
    };
    assert_eq!(
        told(&mut local, participant_menu::Message::CommunityMute(false)),
        [format!(
            "ServerMute {{ guild_id: {GUILD:?}, user_id: Snowflake({ADA}), muted: false }}"
        )]
    );
    assert_eq!(
        told(&mut local, participant_menu::Message::CommunityDeafen(true)),
        [format!(
            "ServerDeafen {{ guild_id: {GUILD:?}, user_id: Snowflake({ADA}), deafened: true }}"
        )]
    );
    assert_eq!(
        told(&mut local, participant_menu::Message::MuteSoundboard(true)),
        [format!(
            "SetSoundboardMute {{ user_id: Snowflake({ADA}), muted: true }}"
        )]
    );
    assert_eq!(
        told(&mut local, participant_menu::Message::MoveTo(LOUNGE)),
        [format!(
            "MoveUser {{ guild_id: {GUILD:?}, user_id: Snowflake({ADA}), connection_id: \
             Some(\"{ADAS}\"), channel_id: {LOUNGE:?} }}"
        )]
    );
    // An action closes the menu; reopen it for the last one.
    assert!(local.participant_menu.is_none());
    main::update(
        &mut local,
        Message::OpenParticipantMenu {
            user_id: Snowflake(ADA),
            connection_id: Some(ADAS.to_owned()),
            position: AT,
        },
        &app,
    );
    assert_eq!(
        told(&mut local, participant_menu::Message::Disconnect),
        [format!(
            "DisconnectUser {{ guild_id: {GUILD:?}, user_id: Snowflake({ADA}), connection_id: \
             Some(\"{ADAS}\") }}"
        )]
    );
}

#[test]
fn menu_items_for_self() {
    let mut app = in_call();
    assert_eq!(
        labels(&app, CHARLIE, Some(MINE)),
        [
            "View profile",
            "Mention",
            "Mute",
            "Deafen",
            "Voice & video settings",
            "Community mute",
            "Community deafen",
            "Copy user ID",
        ]
    );
    // The checkboxes follow the user's own switches.
    user(&mut app, UserAction::ToggleSelfDeaf);
    let model = participant_menu::model(&app, Snowflake(CHARLIE), Some(MINE));
    assert_eq!(
        model.groups[1],
        [Entry::Mute(true), Entry::Deafen(true), Entry::VoiceSettings]
    );

    // And they do what the user area's buttons do.
    let mut local = Local::default();
    main::update(
        &mut local,
        Message::OpenParticipantMenu {
            user_id: Snowflake(CHARLIE),
            connection_id: Some(MINE.to_owned()),
            position: AT,
        },
        &app,
    );
    let mut told = |message: participant_menu::Message| -> Vec<String> {
        main::update(&mut local, Message::ParticipantMenu(message), &app)
            .into_iter()
            .map(|action| format!("{action:?}"))
            .collect()
    };
    assert_eq!(
        told(participant_menu::Message::ToggleSelfMute),
        ["ToggleSelfMute"]
    );
    assert_eq!(
        told(participant_menu::Message::ToggleSelfDeaf),
        ["ToggleSelfDeaf"]
    );
    assert_eq!(
        told(participant_menu::Message::OpenVoiceSettings),
        ["OpenSettings(Some(VoiceVideo))"]
    );
}

#[test]
fn moderation_items_need_permissions() {
    let mut app = in_call();
    add_lounge(&mut app);
    let member = Permissions::VIEW_CHANNEL | Permissions::CONNECT | Permissions::SPEAK;
    plain_member(&mut app, member);
    assert_eq!(
        labels(&app, ADA, Some(ADAS)),
        [
            "View profile",
            "Message",
            "Start voice call",
            "Add note",
            "User volume",
            "Mute",
            "Entrance sound",
            "Mute soundboard",
            "Change friend nickname",
            "Remove friend",
            "Block",
            "Copy user ID",
        ]
    );
    assert_eq!(
        labels(&app, CHARLIE, Some(MINE)),
        [
            "View profile",
            "Mute",
            "Deafen",
            "Voice & video settings",
            "Copy user ID"
        ]
    );

    plain_member(&mut app, member | Permissions::MUTE_MEMBERS);
    assert_eq!(
        labels(&app, ADA, Some(ADAS)),
        [
            // Without SEND_MESSAGES in #general, no "Mention" (#476).
            "View profile",
            "Message",
            "Start voice call",
            "Add note",
            "User volume",
            "Mute",
            "Entrance sound",
            "Mute soundboard",
            "Change friend nickname",
            "Remove friend",
            "Block",
            "Community mute",
            "Copy user ID",
        ]
    );

    plain_member(
        &mut app,
        member | Permissions::MUTE_MEMBERS | Permissions::DEAFEN_MEMBERS,
    );
    assert_eq!(
        labels(&app, ADA, Some(ADAS)),
        [
            // Without SEND_MESSAGES in #general, no "Mention" (#476).
            "View profile",
            "Message",
            "Start voice call",
            "Add note",
            "User volume",
            "Mute",
            "Entrance sound",
            "Mute soundboard",
            "Change friend nickname",
            "Remove friend",
            "Block",
            "Community mute",
            "Community deafen",
            "Copy user ID",
        ]
    );

    plain_member(&mut app, member | Permissions::MOVE_MEMBERS);
    assert_eq!(
        labels(&app, ADA, Some(ADAS)),
        [
            // Without SEND_MESSAGES in #general, no "Mention" (#476).
            "View profile",
            "Message",
            "Start voice call",
            "Add note",
            "User volume",
            "Mute",
            "Entrance sound",
            "Mute soundboard",
            "Change friend nickname",
            "Remove friend",
            "Block",
            "Move to…",
            "Disconnect device",
            "Copy user ID",
        ]
    );
    // Moving oneself is joining: not in this menu.
    assert_eq!(
        labels(&app, CHARLIE, Some(MINE)),
        [
            "View profile",
            "Mute",
            "Deafen",
            "Voice & video settings",
            "Copy user ID"
        ]
    );
}

#[test]
fn volume_slider_emits_set_user_volume() {
    let mut app = in_call();
    user(
        &mut app,
        UserAction::SetUserVolume {
            user_id: Snowflake(ADA),
            percent: 150,
        },
    );
    let model = participant_menu::model(&app, Snowflake(ADA), Some(ADAS));
    assert_eq!(model.groups[1], [Entry::UserVolume(150)]);

    // Click along the menu's top rows ("Mention" and "Message" first) until the slider
    // answers.
    let mut harness = Harness::new();
    let state = state(ADA, Some(ADAS));
    let mut volumes = Vec::new();
    'search: for y in (80u16..240).step_by(2) {
        let mut frame = harness.frame(participant_menu::view(space().into(), &model, &state));
        let at = Point::new(AT.x + 40.0, f32::from(y));
        for message in harness.click(&mut frame, at, mouse::Button::Left) {
            if let Message::ParticipantMenu(participant_menu::Message::SetVolume(percent)) = message
            {
                volumes.push(percent);
                break 'search;
            }
        }
    }
    let [percent] = volumes.as_slice() else {
        panic!("the slider did not answer: {volumes:?}");
    };
    // Near the left end: far below 100.
    assert!(*percent < 60, "{percent}");

    // The store is told, and the menu stays open while the slider is used.
    let mut local = Local::default();
    main::update(
        &mut local,
        Message::OpenParticipantMenu {
            user_id: Snowflake(ADA),
            connection_id: Some(ADAS.to_owned()),
            position: AT,
        },
        &app,
    );
    let told: Vec<String> = main::update(
        &mut local,
        Message::ParticipantMenu(participant_menu::Message::SetVolume(*percent)),
        &app,
    )
    .into_iter()
    .map(|action| format!("{action:?}"))
    .collect();
    assert_eq!(
        told,
        [format!(
            "SetUserVolume {{ user_id: Snowflake({ADA}), percent: {percent} }}"
        )]
    );
    assert!(local.participant_menu.is_some());

    // The 100 % detent.
    assert_eq!(slider::detent(97), 100);
    assert_eq!(slider::detent(104), 100);
    assert_eq!(slider::detent(90), 90);
    assert_eq!(slider::detent(200), 200);
}

#[test]
fn click_outside_or_escape_closes() {
    let app = in_call();
    let model = participant_menu::model(&app, Snowflake(ADA), Some(ADAS));
    let mut harness = Harness::new();
    let mut frame = harness.frame(participant_menu::view(
        space().into(),
        &model,
        &state(ADA, Some(ADAS)),
    ));
    let published = harness.click(&mut frame, Point::new(800.0, 500.0), mouse::Button::Left);
    assert_eq!(
        published,
        [Message::ParticipantMenu(participant_menu::Message::Close)]
    );

    let mut local = Local::default();
    main::update(
        &mut local,
        Message::OpenParticipantMenu {
            user_id: Snowflake(ADA),
            connection_id: Some(ADAS.to_owned()),
            position: AT,
        },
        &app,
    );
    assert!(local.participant_menu.is_some());
    let told = main::update(
        &mut local,
        Message::ParticipantMenu(participant_menu::Message::Close),
        &app,
    );
    assert!(told.is_empty());
    assert!(local.participant_menu.is_none());
}

// "Entrance sound" (Text chat plan, Task 60; `VoiceParticipantMenuData.tsx:183-193,423-440,886`).

/// The "Entrance sound" row of `user_id`'s menu, and where it is among the rows.
fn entrance_row(app: &App, user_id: u64, connection: Option<&str>) -> Option<Entry> {
    participant_menu::model(app, Snowflake(user_id), connection)
        .groups
        .into_iter()
        .flatten()
        .find(|entry| matches!(entry, Entry::Submenu { .. }))
}

#[test]
fn entrance_submenu_after_mute_for_other_users() {
    let app = in_call();
    let model = participant_menu::model(&app, Snowflake(ADA), Some(ADAS));
    // In the local group, right after "Mute".
    assert_eq!(
        model.groups[2],
        [
            Entry::MutePlayback(false),
            Entry::Submenu {
                label: participant_menu::ENTRANCE_SOUND,
                entries: vec![Entry::MuteEntrance(false), Entry::EntranceVolume(100)],
            },
            Entry::MuteSoundboard(false),
            // Ada is a friend (#636).
            Entry::User(participant_menu::UserRow::ChangeFriendNickname),
            // The owner may change Ada's nickname (Server administration 20).
            Entry::Admin(participant_menu::AdminRow::ChangeNickname),
            Entry::User(participant_menu::UserRow::RemoveFriend),
            Entry::User(participant_menu::UserRow::Block),
        ]
    );
    assert_eq!(participant_menu::ENTRANCE_SOUND, "Entrance sound");
    assert_eq!(participant_menu::MUTE_ENTRANCE_SOUND, "Mute entrance sound");
    assert_eq!(
        participant_menu::ENTRANCE_SOUND_VOLUME,
        "Entrance sound volume"
    );
    // Not on oneself.
    assert_eq!(entrance_row(&app, CHARLIE, Some(MINE)), None);

    // It draws with the submenu open.
    let mut harness = Harness::new();
    let mut state = state(ADA, Some(ADAS));
    // The rows: the slider, a separator, "Mute", then the submenu.
    state.submenu = Some(3);
    let _frame = harness.frame(participant_menu::view(space().into(), &model, &state));
}

#[test]
fn entrance_submenu_in_dm_calls() {
    let mut app = app_with_history(Vec::new());
    let dm = |user: u64, connection: &str| {
        json!({
            "guild_id": null,
            "channel_id": common::DM_ADA.to_string(),
            "user_id": user.to_string(),
            "connection_id": connection,
            "is_mobile": false,
            "mute": false,
            "deaf": false,
            "self_mute": false,
            "self_deaf": false,
            "self_video": false,
            "self_stream": false,
        })
    };
    voice_update(&mut app, dm(CHARLIE, MINE));
    voice_update(&mut app, dm(ADA, ADAS));
    // The original adds it regardless of the guild, unlike "Mute soundboard".
    assert_eq!(
        labels(&app, ADA, Some(ADAS)),
        [
            "View profile",
            "Mention",
            "Message",
            "Start voice call",
            "Add note",
            "User volume",
            "Mute",
            "Entrance sound",
            "Change friend nickname",
            "Remove friend",
            "Block",
            "Copy user ID",
        ]
    );
}

#[test]
fn entrance_mute_and_volume_send_their_actions() {
    let mut app = in_call();
    let mut menu = Some(state(ADA, Some(ADAS)));
    let told = participant_menu::update(
        &mut menu,
        participant_menu::Message::MuteEntrance(true),
        &app,
    );
    assert_eq!(
        format!("{told:?}"),
        format!("[SetEntranceListenerMute {{ user_id: Snowflake({ADA}), muted: true }}]")
    );
    // The checkbox and the slider leave the menu open.
    assert!(menu.is_some());
    for action in told {
        user(&mut app, action);
    }
    let told = participant_menu::update(
        &mut menu,
        participant_menu::Message::SetEntranceVolume(150),
        &app,
    );
    assert_eq!(
        format!("{told:?}"),
        format!("[SetEntranceListenerVolume {{ user_id: Snowflake({ADA}), percent: 150 }}]")
    );
    assert!(menu.is_some());
    for action in told {
        user(&mut app, action);
    }
    assert_eq!(
        entrance_row(&app, ADA, Some(ADAS)),
        Some(Entry::Submenu {
            label: participant_menu::ENTRANCE_SOUND,
            entries: vec![Entry::MuteEntrance(true), Entry::EntranceVolume(150)],
        })
    );
}

#[test]
fn entrance_volume_default_100_max_200() {
    let mut app = in_call();
    assert_eq!(participant_menu::MAX_ENTRANCE_VOLUME, 200);
    let volume = |app: &App| match entrance_row(app, ADA, Some(ADAS)) {
        Some(Entry::Submenu { entries, .. }) => entries.into_iter().find_map(|entry| match entry {
            Entry::EntranceVolume(percent) => Some(percent),
            _ => None,
        }),
        _ => None,
    };
    assert_eq!(volume(&app), Some(100));
    user(
        &mut app,
        UserAction::SetEntranceListenerVolume {
            user_id: Snowflake(ADA),
            percent: 200,
        },
    );
    assert_eq!(volume(&app), Some(200));
    // Past the top, the store keeps 200.
    user(
        &mut app,
        UserAction::SetEntranceListenerVolume {
            user_id: Snowflake(ADA),
            percent: 255,
        },
    );
    assert_eq!(volume(&app), Some(200));
}

/// Opens a menu in the view state.
type OpensMenu = fn(&mut Local);

/// The scroll offsets of the scrollables of a frame, with their bounds.
#[derive(Default)]
struct Scrolls(Vec<(iced::Rectangle, iced::Vector)>);

impl iced::advanced::widget::Operation<Vec<(iced::Rectangle, iced::Vector)>> for Scrolls {
    fn traverse(
        &mut self,
        operate: &mut dyn FnMut(
            &mut dyn iced::advanced::widget::Operation<Vec<(iced::Rectangle, iced::Vector)>>,
        ),
    ) {
        operate(self);
    }

    fn scrollable(
        &mut self,
        _id: Option<&iced::widget::Id>,
        bounds: iced::Rectangle,
        _content_bounds: iced::Rectangle,
        translation: iced::Vector,
        _state: &mut dyn iced::advanced::widget::operation::Scrollable,
    ) {
        self.0.push((bounds, translation));
    }

    fn finish(
        &self,
    ) -> iced::advanced::widget::operation::Outcome<Vec<(iced::Rectangle, iced::Vector)>> {
        iced::advanced::widget::operation::Outcome::Some(self.0.clone())
    }
}

/// How far the sidebar's channel list (the scrollable left of the message view) is
/// scrolled down.
fn channel_list_offset(harness: &mut Harness, frame: &mut headless::Frame<'_, Message>) -> f32 {
    harness
        .run(frame, Scrolls::default())
        .unwrap_or_default()
        .into_iter()
        .find(|(bounds, _)| (72.0..100.0).contains(&bounds.x))
        .map(|(_, translation)| translation.y)
        .unwrap_or_else(|| {
            panic!(
                "the channel list: {:?}",
                harness.run(frame, Scrolls::default())
            )
        })
}

/// #647: the channel list keeps its scroll position while a voice participant's menu is
/// open, as it does for the channel menus: in Forked of the `dailyuse` READY, the list
/// scrolled down to "Small room"'s participants, Grace's menu opens over her row.
#[test]
fn channel_list_keeps_its_scroll_while_the_menu_is_open() {
    use flaxative_ui::screens::main::menus::{Open, Target};
    const GRACE: u64 = common::GRACE;
    const SMALL_ROOM: Snowflake = Snowflake(1_554_245_923_565_993_997);
    let mut app = common::dailyuse_app();
    user(&mut app, UserAction::SelectGuild(Some(GUILD)));
    user(&mut app, UserAction::SelectChannel(common::GENERAL));
    let mut local = Local::default();
    // A short window, so the channel list scrolls.
    let mut harness = Harness::sized(iced::Size::new(900.0, 360.0));
    let model = main::model(&app);
    let mut frame = harness.frame(main::view(
        &model,
        &main::RailModel::solo(&app),
        &local,
        &app,
    ));
    assert_eq!(channel_list_offset(&mut harness, &mut frame), 0.0);
    let in_list = Point::new(150.0, 150.0);
    let _ = harness.event(
        &mut frame,
        in_list,
        &iced::Event::Mouse(mouse::Event::CursorMoved { position: in_list }),
    );
    let _ = harness.event(
        &mut frame,
        in_list,
        &iced::Event::Mouse(mouse::Event::WheelScrolled {
            delta: mouse::ScrollDelta::Pixels { x: 0.0, y: -200.0 },
        }),
    );
    let mut tree = frame.into_tree();
    let mut frame = harness.frame_after(
        main::view(&model, &main::RailModel::solo(&app), &local, &app),
        tree,
    );
    let scrolled = channel_list_offset(&mut harness, &mut frame);
    assert!(scrolled > 50.0, "the list did not scroll: {scrolled}");
    tree = frame.into_tree();

    // Grace's menu, then a channel menu, each opened and closed.
    let menus: [(&str, OpensMenu); 2] = [
        ("participant", |local| {
            local.participant_menu = Some(participant_menu::State {
                user_id: Snowflake(GRACE),
                connection_id: Some("small-room-grace".to_owned()),
                position: Point::new(150.0, 150.0),
                submenu: None,
                surface: participant_menu::Surface::List,
            });
        }),
        ("channel", |local| {
            local.account.menus.open = Some(Open {
                target: Target::Channel(SMALL_ROOM),
                position: Point::new(150.0, 150.0),
                top_right: false,
                submenu: None,
                mark_read: None,
            });
        }),
    ];
    for (name, open) in menus {
        open(&mut local);
        let mut frame = harness.frame_after(
            main::view(&model, &main::RailModel::solo(&app), &local, &app),
            tree,
        );
        assert_eq!(
            channel_list_offset(&mut harness, &mut frame),
            scrolled,
            "the channel list moved when the {name} menu opened"
        );
        tree = frame.into_tree();
        local.participant_menu = None;
        local.account.menus.open = None;
        let mut frame = harness.frame_after(
            main::view(&model, &main::RailModel::solo(&app), &local, &app),
            tree,
        );
        assert_eq!(
            channel_list_offset(&mut harness, &mut frame),
            scrolled,
            "the channel list moved when the {name} menu closed"
        );
        tree = frame.into_tree();
    }
}

/// Makes Ada a member of the guild the store knows, with no role.
fn ada_member(app: &mut App) {
    let member = json!({
        "guild_id": GUILD.to_string(),
        "user": {
            "id": ADA.to_string(),
            "username": "ada",
            "discriminator": "0000",
            "global_name": null,
            "avatar": null,
            "avatar_color": null,
            "bot": false,
            "system": false,
            "flags": 0
        },
        "nick": null,
        "avatar": null,
        "roles": [],
        "joined_at": "2026-10-02T18:04:11.000Z",
        "mute": false,
        "deaf": false,
        "communication_disabled_until": null
    });
    let event = GatewayEvent::from_dispatch("GUILD_MEMBER_ADD", member).expect("a member");
    app.apply(CoreEvent::Gateway(event));
}

/// The rows the member menu offers for `user_id` in the guild, among "Change nickname",
/// "Timeout", "Remove timeout", "Kick member" and "Ban member", by label.
fn user_menu_admin_labels(app: &App, user_id: u64) -> Vec<String> {
    flaxative_core::menus::user(
        app,
        flaxative_core::menus::UserMenuContext {
            user_id: Snowflake(user_id),
            guild_id: Some(GUILD),
            channel_id: None,
            message: None,
        },
    )
    .groups
    .iter()
    .flatten()
    .filter(|item| {
        matches!(
            item.id.as_str(),
            "change-nickname" | "timeout-member" | "remove-timeout" | "kick-member" | "ban-member"
        )
    })
    .map(|item| item.label.clone())
    .collect()
}

/// Server administration 20 (spec §3.1 row 68): the participant menu's nickname, timeout,
/// kick and ban rows are the member menu's, in `VoiceParticipantMenuData.tsx`'s places, and
/// send what the member menu's rows send.
#[test]
fn participant_menu_rows_match_user_menu() {
    let mut app = in_call();
    ada_member(&mut app);
    let model = participant_menu::model(&app, Snowflake(ADA), Some(ADAS));
    let admin: Vec<String> = model
        .groups
        .iter()
        .flatten()
        .filter_map(|entry| match entry {
            Entry::Admin(row) => Some(row.label().to_owned()),
            _ => None,
        })
        .collect();
    // The owner may do all of it; "Transfer ownership" stays in the member menu.
    assert_eq!(
        admin,
        ["Change nickname", "Timeout", "Kick member", "Ban member"]
    );
    assert_eq!(admin, user_menu_admin_labels(&app, ADA));
    // "Change nickname" ends the local controls; the moderation rows follow "Disconnect
    // device".
    assert_eq!(
        model.labels(),
        [
            "View profile",
            "Mention",
            "Message",
            "Start voice call",
            "Add note",
            "User volume",
            "Mute",
            "Entrance sound",
            "Mute soundboard",
            "Change friend nickname",
            "Change nickname",
            "Remove friend",
            "Block",
            "Community mute",
            "Community deafen",
            "Disconnect device",
            "Timeout",
            "Kick member",
            "Ban member",
            "Copy user ID",
        ]
    );

    // On oneself: no "Change nickname" here (`!isCurrentUser`), and nobody moderates
    // themselves.
    assert!(
        !participant_menu::model(&app, Snowflake(CHARLIE), Some(MINE))
            .groups
            .iter()
            .flatten()
            .any(|entry| matches!(entry, Entry::Admin(_)))
    );

    // A plain member gets none of them, as in the member menu.
    plain_member(
        &mut app,
        Permissions::VIEW_CHANNEL | Permissions::CONNECT | Permissions::SPEAK,
    );
    assert!(user_menu_admin_labels(&app, ADA).is_empty());
    assert!(
        !participant_menu::model(&app, Snowflake(ADA), Some(ADAS))
            .groups
            .iter()
            .flatten()
            .any(|entry| matches!(entry, Entry::Admin(_)))
    );

    // Each row sends the member menu's action and closes the menu.
    let app = {
        let mut app = in_call();
        ada_member(&mut app);
        app
    };
    let rows = [
        (
            participant_menu::AdminRow::ChangeNickname,
            format!(
                "Admin(Member(OpenNickname {{ guild_id: {GUILD:?}, user_id: Snowflake({ADA}) }}))"
            ),
        ),
        (
            participant_menu::AdminRow::Timeout,
            format!(
                "Admin(Member(OpenTimeout {{ guild_id: {GUILD:?}, user_id: Snowflake({ADA}) }}))"
            ),
        ),
        (
            participant_menu::AdminRow::Kick,
            format!(
                "Admin(Member(Kick {{ guild_id: {GUILD:?}, user_id: Snowflake({ADA}), confirmed: false }}))"
            ),
        ),
        (
            participant_menu::AdminRow::Ban,
            format!("Admin(Member(OpenBan {{ guild_id: {GUILD:?}, user_id: Snowflake({ADA}) }}))"),
        ),
    ];
    for (row, expected) in rows {
        let mut local = Local::default();
        main::update(
            &mut local,
            Message::OpenParticipantMenu {
                user_id: Snowflake(ADA),
                connection_id: Some(ADAS.to_owned()),
                position: AT,
            },
            &app,
        );
        let told: Vec<String> = main::update(
            &mut local,
            Message::ParticipantMenu(participant_menu::Message::Admin(row)),
            &app,
        )
        .into_iter()
        .map(|action| format!("{action:?}"))
        .collect();
        assert_eq!(told, [expected], "{row:?}");
        assert!(local.participant_menu.is_none());
    }
    // "Remove timeout" is not red; the others but "Change nickname" are.
    assert!(!participant_menu::AdminRow::RemoveTimeout.danger());
    assert!(!participant_menu::AdminRow::ChangeNickname.danger());
    assert!(participant_menu::AdminRow::Ban.danger());
}

/// `user` in #Hangout as `connection`, with the camera on (the voice state and the room's
/// publication).
fn camera_on(app: &mut App, user_id: u64, connection: &str) {
    let mut state = voice_state(user_id, connection);
    state["self_video"] = true.into();
    voice_update(app, state);
    if user_id == CHARLIE && connection == MINE {
        return;
    }
    let identity = format!("user_{user_id}_{connection}");
    app.apply(CoreEvent::Voice(VoiceEvent::ParticipantJoined {
        identity: identity.clone(),
    }));
    app.apply(CoreEvent::Voice(VoiceEvent::TrackPublished {
        identity,
        sid: format!("TR_cam_{connection}"),
        source: flaxative_core::voice::TrackSource::Camera,
    }));
}

fn tile_labels(app: &App, user_id: u64, connection: Option<&str>) -> Vec<&'static str> {
    participant_menu::model_on(
        app,
        Snowflake(user_id),
        connection,
        participant_menu::Surface::CallTile,
    )
    .labels()
}

#[test]
fn participant_menu_rows_self_other_other_device() {
    let mut app = in_call();
    camera_on(&mut app, ADA, ADAS);
    // Another user's camera tile (`VoiceParticipantMenuData.tsx:480-528,895-929`): "Focus this
    // person" and "Disable video locally" after the local controls, "Show non-video
    // participants" in its own group before the moderation.
    assert_eq!(
        tile_labels(&app, ADA, Some(ADAS)),
        [
            "View profile",
            "Mention",
            "Message",
            "Start voice call",
            "Add note",
            "User volume",
            "Mute",
            "Entrance sound",
            "Mute soundboard",
            "Focus this person",
            "Disable video locally",
            "Change friend nickname",
            "Change nickname",
            "Remove friend",
            "Block",
            "Show non-video participants",
            "Community mute",
            "Community deafen",
            "Disconnect device",
            "Timeout",
            "Kick member",
            "Ban member",
            "Copy user ID",
        ]
    );
    // From the sidebar: no "Show non-video participants" (call tiles only).
    assert!(!labels(&app, ADA, Some(ADAS)).contains(&"Show non-video participants"));
    assert!(labels(&app, ADA, Some(ADAS)).contains(&"Focus this person"));
    // Without a camera: neither "Focus this person" nor "Disable video locally".
    let mut off = voice_state(ADA, ADAS);
    off["self_video"] = false.into();
    voice_update(&mut app, off);
    app.apply(CoreEvent::Voice(VoiceEvent::TrackUnpublished {
        identity: format!("user_{ADA}_{ADAS}"),
        sid: format!("TR_cam_{ADAS}"),
    }));
    let rows = tile_labels(&app, ADA, Some(ADAS));
    assert!(!rows.contains(&"Focus this person"), "{rows:?}");
    assert!(!rows.contains(&"Disable video locally"), "{rows:?}");
    camera_on(&mut app, ADA, ADAS);

    // "Disable video locally" is a checkbox; "Focus this person" pins and becomes "Unfocus".
    let mut local = Local::default();
    main::update(
        &mut local,
        Message::Call(
            flaxative_ui::screens::main::call::Message::OpenParticipantMenu {
                user_id: Snowflake(ADA),
                connection_id: ADAS.to_owned(),
                position: AT,
            },
        ),
        &app,
    );
    let told = |local: &mut Local, app: &App, message| -> Vec<String> {
        main::update(local, Message::ParticipantMenu(message), app)
            .into_iter()
            .map(|action| format!("{action:?}"))
            .collect()
    };
    assert_eq!(
        told(
            &mut local,
            &app,
            participant_menu::Message::DisableVideoLocally(true)
        ),
        [format!(
            "{:?}",
            UserAction::Camera(
                flaxative_core::voice::camera::CameraAction::SetDisabledLocally {
                    connection_id: ADAS.to_owned(),
                    disabled: true,
                }
            )
        )]
    );
    assert!(local.participant_menu.is_some(), "a checkbox keeps it open");
    assert_eq!(
        told(
            &mut local,
            &app,
            participant_menu::Message::ShowNonVideo(false)
        ),
        [format!(
            "{:?}",
            UserAction::SetVoiceSetting(
                flaxative_core::voice::VoiceSettingChange::ShowNonVideoParticipants(false)
            )
        )]
    );
    let focus = UserAction::Camera(flaxative_core::voice::camera::CameraAction::Focus(
        flaxative_core::voice::camera::ConnectionRef {
            user_id: Snowflake(ADA),
            connection_id: ADAS.to_owned(),
        },
    ));
    assert_eq!(
        told(&mut local, &app, participant_menu::Message::Focus),
        [format!("{focus:?}")]
    );
    assert!(local.participant_menu.is_none());
    user(&mut app, focus);
    let rows = tile_labels(&app, ADA, Some(ADAS));
    assert!(rows.contains(&"Unfocus"), "{rows:?}");
    assert!(rows.contains(&"Disable video locally"), "{rows:?}");
    // On her second device, it is "Focus this device".
    camera_on(&mut app, ADA, "brisk-otter");
    assert!(tile_labels(&app, ADA, Some("brisk-otter")).contains(&"Focus this device"));

    // Oneself, camera off, on the own tile: "Preview camera" before the voice settings.
    assert_eq!(
        tile_labels(&app, CHARLIE, Some(MINE)),
        [
            "View profile",
            "Mention",
            "Mute",
            "Deafen",
            "Preview camera",
            "Voice & video settings",
            "Show non-video participants",
            "Community mute",
            "Community deafen",
            "Copy user ID",
        ]
    );
    // Its row opens the preview.
    let mut local = Local::default();
    main::update(
        &mut local,
        Message::Call(
            flaxative_ui::screens::main::call::Message::OpenParticipantMenu {
                user_id: Snowflake(CHARLIE),
                connection_id: MINE.to_owned(),
                position: AT,
            },
        ),
        &app,
    );
    assert_eq!(
        told(&mut local, &app, participant_menu::Message::PreviewCamera),
        [format!(
            "{:?}",
            UserAction::Camera(flaxative_core::voice::camera::CameraAction::OpenPreview)
        )]
    );
    // With the camera on: no preview, "Focus this person" instead.
    camera_on(&mut app, CHARLIE, MINE);
    let rows = tile_labels(&app, CHARLIE, Some(MINE));
    assert!(!rows.contains(&"Preview camera"), "{rows:?}");
    // From the sidebar, never the preview.
    voice_update(&mut app, voice_state(CHARLIE, MINE));
    assert!(!labels(&app, CHARLIE, Some(MINE)).contains(&"Preview camera"));

    // Oneself on another device with its camera on: "Turn off device camera" on that
    // device's row, "Turn off all device cameras" on the row of the user as a whole.
    camera_on(&mut app, CHARLIE, "plum-heron");
    let rows = labels(&app, CHARLIE, Some("plum-heron"));
    assert!(rows.contains(&"Turn off device camera"), "{rows:?}");
    assert!(!labels(&app, CHARLIE, Some(MINE)).contains(&"Turn off device camera"));
    let rows = labels(&app, CHARLIE, None);
    assert!(rows.contains(&"Turn off all device cameras"), "{rows:?}");
    let mut local = Local::default();
    main::update(
        &mut local,
        Message::OpenParticipantMenu {
            user_id: Snowflake(CHARLIE),
            connection_id: Some("plum-heron".to_owned()),
            position: AT,
        },
        &app,
    );
    assert_eq!(
        told(
            &mut local,
            &app,
            participant_menu::Message::TurnOffDeviceCamera
        ),
        [format!(
            "{:?}",
            UserAction::Camera(flaxative_core::voice::camera::CameraAction::TurnOffDevice(
                "plum-heron".to_owned()
            ))
        )]
    );
    let mut local = Local::default();
    main::update(
        &mut local,
        Message::OpenParticipantMenu {
            user_id: Snowflake(CHARLIE),
            connection_id: None,
            position: AT,
        },
        &app,
    );
    assert_eq!(
        told(
            &mut local,
            &app,
            participant_menu::Message::TurnOffAllDeviceCameras
        ),
        [format!(
            "{:?}",
            UserAction::Camera(flaxative_core::voice::camera::CameraAction::TurnOffAllDevices)
        )]
    );
    // "Unfocus" from the menu.
    let mut local = Local::default();
    main::update(
        &mut local,
        Message::OpenParticipantMenu {
            user_id: Snowflake(ADA),
            connection_id: Some(ADAS.to_owned()),
            position: AT,
        },
        &app,
    );
    assert_eq!(
        told(&mut local, &app, participant_menu::Message::Unfocus),
        [format!(
            "{:?}",
            UserAction::Camera(flaxative_core::voice::camera::CameraAction::Unfocus)
        )]
    );
}
