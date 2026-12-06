//! The stream context menu (Screen share plan, Task 27; spec §10 "Stream context menu"):
//! its rows for the own stream and for a watched or unwatched stream of someone else, in
//! the original's order (`VoiceParticipantStreamMenuBuilder.tsx:72-272`), what they tell
//! the store, the right-click on a stream tile that opens it, and the stream section of
//! the voice participant menu.
//!
//! The store is driven through `App::apply` with the fixtures; the widgets run through
//! iced's widget protocol with the software renderer.

use flaxative_core::voice::{TrackSource, VoiceEvent};
use flaxative_core::{App, CoreEvent, UserAction};
use flaxative_ui::Local;
use flaxative_ui::screens::main::call::{self, CallViewModel, stream_tile};
use flaxative_ui::screens::main::stream_menu::{self, Entry};
use flaxative_ui::screens::main::{self, Message, participant_menu};
use flaxative_video::FrameBus;
use fluxer_proto::stream::StreamKey;
use fluxer_proto::{GatewayEvent, Snowflake};
use iced::widget::space;
use iced::{Event, Point, mouse};
use serde_json::Value;

mod common;
mod headless;
use common::{
    ADA, BOB, CHARLIE, GUILD, HANGOUT, app_with_history, user, voice_state, voice_update,
};
use headless::Harness;

/// The connection id of `fixtures/gateway/voice_server_update.json`.
const MINE: &str = "amber-kestrel";
const ADAS: &str = "brisk-marten";
const BOBS: &str = "quiet-otter";
/// Where the menu opens.
const AT: Point = Point::new(120.0, 80.0);

fn key(connection: &str) -> StreamKey {
    StreamKey::new(Some(GUILD), Some(HANGOUT), connection)
}

/// In #Hangout and looking at it: joined, the server answered, the room is up and the
/// gateway reported the own voice state.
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
    user(&mut app, UserAction::SelectChannel(HANGOUT));
    app
}

/// `user` enters #Hangout as `connection`, sharing a screen; with `audio` its sound too.
fn streamer(app: &mut App, user: u64, connection: &str, audio: bool) {
    let mut state = voice_state(user, connection);
    state["self_stream"] = true.into();
    voice_update(app, state);
    let identity = format!("user_{user}_{connection}");
    let room = |app: &mut App, event| app.apply(CoreEvent::Voice(event));
    room(
        app,
        VoiceEvent::ParticipantJoined {
            identity: identity.clone(),
        },
    );
    room(
        app,
        VoiceEvent::TrackPublished {
            identity: identity.clone(),
            sid: format!("TR_{connection}_screen"),
            source: TrackSource::ScreenShare,
        },
    );
    if audio {
        room(
            app,
            VoiceEvent::TrackPublished {
                identity,
                sid: format!("TR_{connection}_screen_audio"),
                source: TrackSource::ScreenShareAudio,
            },
        );
    }
}

/// This client shares its screen.
fn sharing(app: &mut App) {
    let mut state = voice_state(CHARLIE, MINE);
    state["self_stream"] = true.into();
    voice_update(app, state);
}

fn labels(app: &App, connection: &str) -> Vec<&'static str> {
    stream_menu::model(app, &key(connection))
        .unwrap_or_else(|| panic!("a stream menu for {connection}"))
        .labels()
}

/// Opens the stream menu of `connection` as the tile's right-click does.
fn open(local: &mut Local, app: &App, connection: &str) {
    main::update(
        local,
        Message::Call(call::Message::OpenStreamMenu {
            key: key(connection),
            position: AT,
        }),
        app,
    );
}

/// What `message` in the open stream menu tells the store, as `Debug` text.
fn told(local: &mut Local, app: &App, message: stream_menu::Message) -> Vec<String> {
    main::update(local, Message::StreamMenu(message), app)
        .into_iter()
        .map(|action| format!("{action:?}"))
        .collect()
}

fn debug(action: UserAction) -> String {
    format!("{action:?}")
}

#[test]
fn items_for_own_stream() {
    let mut app = in_call();
    sharing(&mut app);
    // "Stop streaming" (danger) and "Change stream", then "More options".
    assert_eq!(
        labels(&app, MINE),
        ["Stop streaming", "Change stream", "More options"]
    );
    let model = stream_menu::model(&app, &key(MINE)).expect("the own menu");
    assert!(model.own);
    assert_eq!(
        model.groups,
        [
            vec![Entry::StopStreaming, Entry::ChangeStream],
            vec![Entry::MoreOptions {
                show_my_own: true,
                pause_on_unfocus: true,
            }],
        ]
    );
    // The submenu's rows.
    assert_eq!(
        stream_menu::MORE_OPTIONS_ITEMS,
        [
            "Show my screen share",
            "Pause preview when Fluxer isn\u{2019}t focused"
        ]
    );

    // What the rows tell the store. The checkboxes leave the menu open.
    let mut local = Local::default();
    open(&mut local, &app, MINE);
    assert!(local.stream_menu.is_some());
    assert_eq!(
        told(
            &mut local,
            &app,
            stream_menu::Message::ShowMyOwnScreenShare(false)
        ),
        [debug(UserAction::SetVoiceSetting(
            flaxative_core::voice::VoiceSettingChange::ShowMyOwnScreenShare(false)
        ))]
    );
    assert_eq!(
        told(
            &mut local,
            &app,
            stream_menu::Message::PauseOnUnfocus(false)
        ),
        [debug(UserAction::SetVoiceSetting(
            flaxative_core::voice::VoiceSettingChange::PauseOwnPreviewOnUnfocus(false)
        ))]
    );
    assert!(local.stream_menu.is_some());
    // The actions close it.
    assert_eq!(
        told(&mut local, &app, stream_menu::Message::ChangeStream),
        [debug(UserAction::OpenScreenSharePicker { switch: true })]
    );
    assert!(local.stream_menu.is_none());
    open(&mut local, &app, MINE);
    assert_eq!(
        told(&mut local, &app, stream_menu::Message::StopStreaming),
        [debug(UserAction::StopScreenShare)]
    );
    assert!(local.stream_menu.is_none());

    // The checkboxes follow the settings.
    user(
        &mut app,
        UserAction::SetVoiceSetting(
            flaxative_core::voice::VoiceSettingChange::ShowMyOwnScreenShare(false),
        ),
    );
    let model = stream_menu::model(&app, &key(MINE)).expect("the own menu");
    assert_eq!(
        model.groups[1],
        [Entry::MoreOptions {
            show_my_own: false,
            pause_on_unfocus: true,
        }]
    );

    // Nobody else's stream has "More options" (its only other row, "Copy stats JSON", is
    // left out); a connection that does not share has no menu.
    streamer(&mut app, ADA, ADAS, true);
    assert!(!labels(&app, ADAS).contains(&"More options"));
    assert!(stream_menu::model(&app, &key(BOBS)).is_none());
}

#[test]
fn items_for_watched_and_unwatched() {
    let mut app = in_call();
    streamer(&mut app, ADA, ADAS, true);
    streamer(&mut app, BOB, BOBS, false);

    // Not watched: "Watch stream" alone, even with sound.
    assert_eq!(labels(&app, ADAS), ["Watch stream"]);
    assert_eq!(labels(&app, BOBS), ["Watch stream"]);
    assert!(!stream_menu::model(&app, &key(ADAS)).expect("a menu").own);

    // Watched: "Stop watching"; with sound, "Mute" and "Stream volume" in a group of
    // their own.
    user(&mut app, UserAction::WatchStream(key(ADAS)));
    user(&mut app, UserAction::AddStream(key(BOBS)));
    assert_eq!(
        labels(&app, ADAS),
        ["Stop watching", "Mute", "Stream volume"]
    );
    assert_eq!(
        stream_menu::model(&app, &key(ADAS)).expect("a menu").groups,
        [
            vec![Entry::StopWatching],
            vec![Entry::Mute(false), Entry::Volume(100)],
        ]
    );
    assert_eq!(labels(&app, BOBS), ["Stop watching"]);

    // What the rows tell the store; both close the menu.
    let mut local = Local::default();
    open(&mut local, &app, ADAS);
    assert_eq!(
        told(&mut local, &app, stream_menu::Message::StopWatching),
        [debug(UserAction::StopWatching(key(ADAS)))]
    );
    assert!(local.stream_menu.is_none());
    user(&mut app, UserAction::StopWatching(key(ADAS)));
    open(&mut local, &app, ADAS);
    assert_eq!(
        told(&mut local, &app, stream_menu::Message::Watch),
        [debug(UserAction::WatchStream(key(ADAS)))]
    );
    assert!(local.stream_menu.is_none());

    // Close and Escape-like closing do nothing else.
    open(&mut local, &app, ADAS);
    assert!(told(&mut local, &app, stream_menu::Message::Close).is_empty());
    assert!(local.stream_menu.is_none());
}

#[test]
fn volume_and_mute_emit() {
    let mut app = in_call();
    streamer(&mut app, ADA, ADAS, true);
    user(&mut app, UserAction::WatchStream(key(ADAS)));

    // A right-click on the tile opens the menu where the cursor is.
    let tile = match call::model(&app) {
        Some(CallViewModel::Call(model)) => model
            .streams
            .into_iter()
            .find(|tile| tile.key == key(ADAS))
            .expect("ada's stream tile"),
        other => panic!("expected the call view, got {other:?}"),
    };
    let bus = FrameBus::new();
    let mut harness = Harness::new();
    let mut frame = harness.frame(stream_tile::view(&tile, &bus, 320.0, 180.0));
    let at = Point::new(160.0, 120.0);
    let opened = harness.event(
        &mut frame,
        at,
        &Event::Mouse(mouse::Event::ButtonPressed(mouse::Button::Right)),
    );
    assert_eq!(
        opened,
        [call::Message::OpenStreamMenu {
            key: key(ADAS),
            position: at,
        }]
    );
    assert_eq!(
        call::Message::OpenStreamMenu {
            key: key(ADAS),
            position: at
        }
        .into_action()
        .map(debug),
        None
    );

    // The slider and the checkbox tell the store and leave the menu open.
    let mut local = Local::default();
    open(&mut local, &app, ADAS);
    assert_eq!(
        told(&mut local, &app, stream_menu::Message::SetVolume(150)),
        [debug(UserAction::SetStreamVolume {
            key: key(ADAS),
            percent: 150,
        })]
    );
    assert_eq!(
        told(&mut local, &app, stream_menu::Message::SetMuted(true)),
        [debug(UserAction::SetStreamMuted {
            key: key(ADAS),
            muted: true,
        })]
    );
    assert!(local.stream_menu.is_some());

    // The store's answer shows in the rows.
    user(
        &mut app,
        UserAction::SetStreamVolume {
            key: key(ADAS),
            percent: 150,
        },
    );
    user(
        &mut app,
        UserAction::SetStreamMuted {
            key: key(ADAS),
            muted: true,
        },
    );
    let model = stream_menu::model(&app, &key(ADAS)).expect("a menu");
    assert_eq!(model.groups[1], [Entry::Mute(true), Entry::Volume(150)]);

    // Drawn: dragging along the slider row sets the volume (0–200, snapping to 100 near
    // it) and the "Mute" row unmutes.
    let state = local.stream_menu.clone().expect("the open menu");
    let mut hits: Vec<Message> = Vec::new();
    for y in (0..240).step_by(2) {
        for x in (0..360).step_by(4) {
            let mut frame = harness.frame(stream_menu::view(space().into(), &model, &state));
            let at = Point::new(f32::from(x as u16), f32::from(y as u16));
            for message in harness.click(&mut frame, at, mouse::Button::Left) {
                if !hits.contains(&message) {
                    hits.push(message);
                }
            }
        }
    }
    let volumes: Vec<u8> = hits
        .iter()
        .filter_map(|message| match message {
            Message::StreamMenu(stream_menu::Message::SetVolume(percent)) => Some(*percent),
            _ => None,
        })
        .collect();
    assert!(!volumes.is_empty(), "{hits:?}");
    assert!(volumes.iter().all(|percent| *percent <= 200), "{volumes:?}");
    assert!(volumes.iter().any(|percent| *percent < 50), "{volumes:?}");
    assert!(volumes.iter().any(|percent| *percent > 150), "{volumes:?}");
    assert!(
        volumes
            .iter()
            .all(|percent| !(95..=105).contains(percent) || *percent == 100),
        "{volumes:?}"
    );
    assert!(
        hits.contains(&Message::StreamMenu(stream_menu::Message::SetMuted(false))),
        "{hits:?}"
    );
}

#[test]
fn participant_menu_has_stream_section_when_streaming() {
    let mut app = in_call();
    voice_update(&mut app, voice_state(ADA, ADAS));
    // Not streaming: no stream rows.
    let plain = participant_menu::model(&app, Snowflake(ADA), Some(ADAS)).labels();
    assert!(!plain.contains(&"Watch stream"), "{plain:?}");

    // Streaming: the stream menu's rows after the listener's own controls, before the
    // moderation rows.
    streamer(&mut app, ADA, ADAS, true);
    assert_eq!(
        participant_menu::model(&app, Snowflake(ADA), Some(ADAS)).labels(),
        [
            // "View profile", "Mention", "Message", "Start voice call" and "Add note" first (#476, #636).
            "View profile",
            "Mention",
            "Message",
            "Start voice call",
            "Add note",
            "User volume",
            "Mute",
            "Entrance sound",
            "Mute soundboard",
            // The member administration rows of Server administration 20.
            "Change friend nickname",
            "Change nickname",
            "Remove friend",
            "Block",
            "Watch stream",
            "Community mute",
            "Community deafen",
            "Disconnect device",
            "Timeout",
            "Kick member",
            "Ban member",
            "Copy user ID",
        ]
    );
    user(&mut app, UserAction::WatchStream(key(ADAS)));
    let model = participant_menu::model(&app, Snowflake(ADA), Some(ADAS));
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
            "Stop watching",
            "Mute",
            "Stream volume",
            "Community mute",
            "Community deafen",
            "Disconnect device",
            "Timeout",
            "Kick member",
            "Ban member",
            "Copy user ID",
        ]
    );
    assert!(
        model.groups.iter().any(|group| group
            == &[Entry::Mute(false), Entry::Volume(100)].map(participant_menu::Entry::Stream)),
        "{model:?}"
    );

    // The section's rows tell the store about the stream.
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
    let mut told = |message: stream_menu::Message| -> Vec<String> {
        main::update(
            &mut local,
            Message::ParticipantMenu(participant_menu::Message::Stream(message)),
            &app,
        )
        .into_iter()
        .map(debug)
        .collect()
    };
    assert_eq!(
        told(stream_menu::Message::SetVolume(40)),
        [debug(UserAction::SetStreamVolume {
            key: key(ADAS),
            percent: 40,
        })]
    );
    assert_eq!(
        told(stream_menu::Message::StopWatching),
        [debug(UserAction::StopWatching(key(ADAS)))]
    );
    assert!(local.participant_menu.is_none());

    // Oneself while sharing: the own stream's rows after mute, deafen and the settings.
    sharing(&mut app);
    assert_eq!(
        participant_menu::model(&app, Snowflake(CHARLIE), Some(MINE)).labels(),
        [
            "View profile",
            "Mention",
            "Mute",
            "Deafen",
            "Voice & video settings",
            "Stop streaming",
            "Change stream",
            "More options",
            "Community mute",
            "Community deafen",
            "Copy user ID",
        ]
    );
}
