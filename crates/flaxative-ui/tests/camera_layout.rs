//! The call layout with cameras (Camera plan, Task 16; spec §10.3): "Show non-video
//! participants" reads the room's camera publications, "Focus this person" pins a
//! participant's tile large and "Unfocus" returns, "Grid view" keeps the grid, a watched
//! stream is still the default focus, fullscreen on a camera has no volume control, the
//! "More options" rows of a guild and a DM call, the "Hide your own camera?" confirmation,
//! and the guild rail's camera badge. The store is driven through `App::apply` with the
//! fixtures; the widgets run through iced's widget protocol with the software renderer. No
//! camera is opened: the pictures are `TestPattern::camera` frames on a `FrameBus`.

use flaxative_core::selectors::VoiceBadge;
use flaxative_core::voice::camera::{CameraAction, ConnectionRef};
use flaxative_core::voice::{CallLayout, TrackSource, VoiceEvent, VoiceSettingChange};
use flaxative_core::{App, CoreEvent, UserAction};
use flaxative_ui::Local;
use flaxative_ui::screens::main::call::focus::Target;
use flaxative_ui::screens::main::call::grid::Entry;
use flaxative_ui::screens::main::call::{self, CallViewModel, Message, more_options};
use flaxative_ui::screens::main::modals::hide_own_camera;
use flaxative_ui::screens::main::{self, participant_menu};
use fluxer_proto::stream::StreamKey;
use fluxer_proto::{GatewayEvent, Snowflake};
use iced::{Point, Size, mouse};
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

fn room(app: &mut App, event: VoiceEvent) {
    app.apply(CoreEvent::Voice(event));
}

fn identity(user: u64, connection: &str) -> String {
    format!("user_{user}_{connection}")
}

fn key(connection: &str) -> StreamKey {
    StreamKey::new(Some(GUILD), Some(HANGOUT), connection)
}

/// In #Hangout and looking at it: joined, the server answered, the room is up.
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
    room(&mut app, VoiceEvent::Connected);
    voice_update(&mut app, voice_state(CHARLIE, MINE));
    user(&mut app, UserAction::SelectChannel(HANGOUT));
    app
}

/// `user` enters #Hangout as `connection` with the camera published by the room; the voice
/// state says `self_video` when `state_says`.
fn enter_with_camera(app: &mut App, user: u64, connection: &str, state_says: bool) {
    let mut state = voice_state(user, connection);
    state["self_video"] = state_says.into();
    voice_update(app, state);
    room(
        app,
        VoiceEvent::ParticipantJoined {
            identity: identity(user, connection),
        },
    );
    room(
        app,
        VoiceEvent::TrackPublished {
            identity: identity(user, connection),
            sid: format!("TR_cam_{connection}"),
            source: TrackSource::Camera,
        },
    );
}

/// `user` enters #Hangout as `connection` without a camera.
fn enter_without_camera(app: &mut App, user: u64, connection: &str) {
    voice_update(app, voice_state(user, connection));
    room(
        app,
        VoiceEvent::ParticipantJoined {
            identity: identity(user, connection),
        },
    );
}

/// bob shares his screen.
fn bob_streams(app: &mut App) {
    let mut state = voice_state(BOB, BOBS);
    state["self_stream"] = true.into();
    voice_update(app, state);
    room(
        app,
        VoiceEvent::ParticipantJoined {
            identity: identity(BOB, BOBS),
        },
    );
    room(
        app,
        VoiceEvent::TrackPublished {
            identity: identity(BOB, BOBS),
            sid: "TR_bob_screen".to_owned(),
            source: TrackSource::ScreenShare,
        },
    );
}

fn call_model(app: &App) -> call::CallModel {
    match call::model(app) {
        Some(CallViewModel::Call(model)) => model,
        other => panic!("expected the call view, got {other:?}"),
    }
}

/// The connections of the participant tiles and the stream tiles' sharers the grid shows,
/// in order (a stream as `stream:<connection>`).
fn grid_entries(app: &App) -> Vec<String> {
    let call = call_model(app);
    call::grid::shown(&call)
        .into_iter()
        .map(|entry| match entry {
            Entry::Participant(index) => call.tiles[index].connection_id.clone(),
            Entry::Stream(index) => format!("stream:{}", call.streams[index].key.connection_id),
        })
        .collect()
}

/// What the call view draws large: `stream:<connection>`, the participant's connection, or
/// nothing.
fn large(app: &App, state: &call::State) -> Option<String> {
    let call = call_model(app);
    call::main_target(&call, state).map(|target| match target {
        Target::Stream(tile) => format!("stream:{}", tile.key.connection_id),
        Target::Participant(tile) => tile.connection_id.clone(),
    })
}

fn focus(app: &mut App, user_id: u64, connection: &str) {
    user(
        app,
        UserAction::Camera(CameraAction::Focus(ConnectionRef {
            user_id: Snowflake(user_id),
            connection_id: connection.to_owned(),
        })),
    );
}

#[test]
fn non_video_off_keeps_camera_and_stream_tiles() {
    let mut app = in_call();
    // ada's camera is published, her voice state has not said so yet (row 28: the room
    // first); bob shares a screen without a camera.
    enter_with_camera(&mut app, ADA, ADAS, false);
    bob_streams(&mut app);
    assert_eq!(
        grid_entries(&app),
        [ADAS, MINE, BOBS, &format!("stream:{BOBS}")]
    );
    user(
        &mut app,
        UserAction::SetVoiceSetting(VoiceSettingChange::ShowNonVideoParticipants(false)),
    );
    // Off: ada's camera tile and bob's stream stay, charlie and bob go.
    assert_eq!(grid_entries(&app), [ADAS, &format!("stream:{BOBS}")]);

    // A camera publication that is muted counts as off, even though the voice state says on.
    room(
        &mut app,
        VoiceEvent::TrackMuted {
            identity: identity(ADA, ADAS),
            sid: format!("TR_cam_{ADAS}"),
            muted: true,
        },
    );
    let mut state = voice_state(ADA, ADAS);
    state["self_video"] = true.into();
    voice_update(&mut app, state);
    // Nobody has a live camera now: bob's stream alone, as the original's grid then holds
    // the screen shares alone.
    assert_eq!(grid_entries(&app), [format!("stream:{BOBS}")]);
}

#[test]
fn nobody_with_camera_keeps_everybody() {
    let mut app = in_call();
    enter_without_camera(&mut app, ADA, ADAS);
    enter_without_camera(&mut app, BOB, BOBS);
    user(
        &mut app,
        UserAction::SetVoiceSetting(VoiceSettingChange::ShowNonVideoParticipants(false)),
    );
    // The sidebar's order: by name.
    assert_eq!(grid_entries(&app), [ADAS, MINE, BOBS]);
    // The focus layout's members row follows the same rule: a pinned participant leaves the
    // others, all of them, under it.
    focus(&mut app, ADA, ADAS);
    let mut state = call::State::default();
    state.sync(&app);
    assert_eq!(large(&app, &state).as_deref(), Some(ADAS));
    let call = call_model(&app);
    let target = call::main_target(&call, &state).expect("ada is focused");
    let others: Vec<String> = call::focus::others(&call, &target)
        .into_iter()
        .map(|entry| match entry {
            Entry::Participant(index) => call.tiles[index].connection_id.clone(),
            Entry::Stream(index) => format!("stream:{}", call.streams[index].key.connection_id),
        })
        .collect();
    assert_eq!(others, [MINE, BOBS]);
}

#[test]
fn pin_focuses_tile_and_unfocus_returns() {
    let mut app = in_call();
    enter_with_camera(&mut app, ADA, ADAS, true);
    enter_without_camera(&mut app, BOB, BOBS);
    let mut state = call::State::default();
    state.sync(&app);
    // Nothing is focused by default: the grid shows (spec §10.3).
    assert_eq!(large(&app, &state), None);

    // "Focus this person": ada's tile large, the others in the members row.
    focus(&mut app, ADA, ADAS);
    state.sync(&app);
    assert_eq!(large(&app, &state).as_deref(), Some(ADAS));
    assert_eq!(call_model(&app).pinned.as_deref(), Some(ADAS));
    // The corner controls come with it: the fullscreen button.
    assert!(call::corners_shown(&call_model(&app), &state));
    // A participant without a camera can be pinned too: the avatar large.
    focus(&mut app, BOB, BOBS);
    state.sync(&app);
    assert_eq!(large(&app, &state).as_deref(), Some(BOBS));

    // "Unfocus": back to the grid.
    user(&mut app, UserAction::Camera(CameraAction::Unfocus));
    state.sync(&app);
    assert_eq!(large(&app, &state), None);
    assert!(!call::corners_shown(&call_model(&app), &state));

    // The call view reports the focused camera as shown, with the members' (spec §9).
    focus(&mut app, ADA, ADAS);
    state.sync(&app);
    state.on_screen = true;
    let call = call_model(&app);
    let mut harness = Harness::sized(Size::new(1280.0, 720.0));
    let media = flaxative_ui::screens::main::media::State::default();
    let mut frame = harness.frame(call::view(&call, &media, &state));
    let published = harness.event(
        &mut frame,
        Point::new(1279.0, 719.0),
        &iced::Event::Window(iced::window::Event::RedrawRequested(
            std::time::Instant::now(),
        )),
    );
    assert!(
        published
            .iter()
            .any(|message| *message == Message::ShownCameras(vec![ADAS.to_owned()])),
        "{published:?}"
    );
}

#[test]
fn grid_view_keeps_grid_when_pinned() {
    let mut app = in_call();
    enter_with_camera(&mut app, ADA, ADAS, true);
    user(
        &mut app,
        UserAction::SetVoiceSetting(VoiceSettingChange::CallLayout(CallLayout::Grid)),
    );
    focus(&mut app, ADA, ADAS);
    let mut state = call::State::default();
    state.sync(&app);
    // Pinned in the store, but "Grid view" keeps the grid (as #935 does for streams).
    assert_eq!(call_model(&app).pinned.as_deref(), Some(ADAS));
    assert_eq!(large(&app, &state), None);
    // Pinning does not change the stored layout.
    assert_eq!(
        app.machine.voice.settings.video.call_layout,
        CallLayout::Grid
    );
}

#[test]
fn stream_still_default_focus() {
    let mut app = in_call();
    enter_with_camera(&mut app, ADA, ADAS, true);
    bob_streams(&mut app);
    let mut state = call::State::default();
    state.sync(&app);
    assert_eq!(large(&app, &state), None);
    // Watching bob's stream focuses it, ada's camera or not.
    user(&mut app, UserAction::WatchStream(key(BOBS)));
    state.sync(&app);
    assert_eq!(large(&app, &state), Some(format!("stream:{BOBS}")));
    // Pinning ada afterwards puts her camera large; the stream joins the members row.
    focus(&mut app, ADA, ADAS);
    state.sync(&app);
    assert_eq!(large(&app, &state).as_deref(), Some(ADAS));
    // A stream watched after the pin takes the focus back.
    user(&mut app, UserAction::StopWatching(key(BOBS)));
    state.sync(&app);
    user(&mut app, UserAction::WatchStream(key(BOBS)));
    state.sync(&app);
    assert_eq!(large(&app, &state), Some(format!("stream:{BOBS}")));
}

#[test]
fn fullscreen_on_camera_has_no_volume() {
    let mut app = in_call();
    enter_with_camera(&mut app, ADA, ADAS, true);
    focus(&mut app, ADA, ADAS);
    let mut state = call::State::default();
    state.sync(&app);
    state.fullscreen = true;
    let call = call_model(&app);
    assert!(call::corners_shown(&call, &state));
    // No volume control on a camera: only "Exit fullscreen".
    assert_eq!(call::corner_volume(&call, &state), None);
    // The bar has no "Stop watching stream" either.
    assert_eq!(call::controls(&call, &state).stop_watching, None);
    let media = flaxative_ui::screens::main::media::State::default();
    let mut harness = Harness::sized(Size::new(1280.0, 720.0));
    let mut frame = harness.frame(call::view(&call, &media, &state));
    let texts: Vec<String> = harness
        .placed(&mut frame)
        .into_iter()
        .map(|(text, _)| text)
        .collect();
    assert!(
        !texts
            .iter()
            .any(|text| text == call::stream_tile::STREAM_VOLUME),
        "{texts:?}"
    );
    // Its fullscreen button leaves fullscreen.
    let hits = (0..60)
        .flat_map(|y| (0..80).map(move |x| (x, y)))
        .step_by(7)
        .flat_map(|(x, y)| {
            let at = Point::new(1279.0 - x as f32, 719.0 - y as f32);
            harness.click(&mut frame, at, mouse::Button::Left)
        })
        .collect::<Vec<_>>();
    assert!(hits.contains(&Message::ToggleFullscreen), "{hits:?}");
}

#[test]
fn more_options_rows_guild_and_dm() {
    let mut app = in_call();
    let menu = more_options::model(&app);
    assert!(!menu.dm);
    assert!(menu.own_camera, "on by default");
    // A guild call: "Grid view", "Show my own camera" between it and "Show non-video
    // participants" (`VoiceSettingsMenus.tsx:775-819`).
    assert_eq!(
        menu.labels(),
        [
            "Grid view",
            "Show my own camera",
            "Show non-video participants"
        ]
    );
    // A DM call: the two camera rows only.
    let dm = more_options::MoreOptions { dm: true, ..menu };
    assert_eq!(
        dm.labels(),
        ["Show my own camera", "Show non-video participants"]
    );
    user(
        &mut app,
        UserAction::SetVoiceSetting(VoiceSettingChange::ShowMyOwnCamera(false)),
    );
    assert!(!more_options::model(&app).own_camera);

    // The row is drawn and a click on it asks to turn it on again.
    let mut harness = Harness::sized(Size::new(1280.0, 720.0));
    let mut frame = harness.frame(more_options::over(
        iced::widget::Space::new()
            .width(iced::Fill)
            .height(iced::Fill)
            .into(),
        Point::new(100.0, 100.0),
        &more_options::model(&app),
        |message| message,
    ));
    let row = harness
        .placed(&mut frame)
        .into_iter()
        .find(|(text, _)| text == more_options::SHOW_MY_OWN_CAMERA)
        .map(|(_, bounds)| bounds.center())
        .expect("the Show my own camera row");
    let hits = harness.click(&mut frame, row, mouse::Button::Left);
    assert_eq!(hits, [Message::SetShowOwnCamera(true)]);
}

/// What the store hears from `message` sent to the main screen.
fn told(local: &mut Local, app: &App, message: Message) -> Vec<String> {
    main::update(local, main::Message::Call(message), app)
        .into_iter()
        .map(|action| format!("{action:?}"))
        .collect()
}

#[test]
fn hide_own_camera_asks_once_unless_skipped() {
    let mut app = in_call();
    let mut local = Local::default();
    local.call.sync(&app);
    local.call.more_options = Some(Point::new(100.0, 100.0));

    // Off asks first: the menu closes, the confirmation opens, nothing is stored yet.
    assert!(told(&mut local, &app, Message::SetShowOwnCamera(false)).is_empty());
    assert_eq!(local.call.more_options, None);
    assert_eq!(
        local.call.hide_own_camera,
        Some(hide_own_camera::State::default())
    );
    // "Cancel": nothing changes.
    assert!(
        told(
            &mut local,
            &app,
            Message::HideOwnCamera(hide_own_camera::Message::Cancel)
        )
        .is_empty()
    );
    assert_eq!(local.call.hide_own_camera, None);

    // "Hide" without "Don't ask me again": hidden, and it asks the next time.
    told(&mut local, &app, Message::SetShowOwnCamera(false));
    assert_eq!(
        told(
            &mut local,
            &app,
            Message::HideOwnCamera(hide_own_camera::Message::Hide)
        ),
        [format!(
            "{:?}",
            UserAction::SetVoiceSetting(VoiceSettingChange::ShowMyOwnCamera(false))
        )]
    );
    assert_eq!(local.call.hide_own_camera, None);
    // On again needs no confirmation.
    assert_eq!(
        told(&mut local, &app, Message::SetShowOwnCamera(true)),
        [format!(
            "{:?}",
            UserAction::SetVoiceSetting(VoiceSettingChange::ShowMyOwnCamera(true))
        )]
    );
    told(&mut local, &app, Message::SetShowOwnCamera(false));
    assert!(local.call.hide_own_camera.is_some(), "it asks again");

    // "Don't ask me again", then "Hide": both stored.
    told(
        &mut local,
        &app,
        Message::HideOwnCamera(hide_own_camera::Message::DontAsk(true)),
    );
    let actions = main::update(
        &mut local,
        main::Message::Call(Message::HideOwnCamera(hide_own_camera::Message::Hide)),
        &app,
    );
    assert_eq!(
        format!("{actions:?}"),
        format!(
            "{:?}",
            [
                UserAction::SetVoiceSetting(VoiceSettingChange::SkipHideOwnCameraConfirm(true)),
                UserAction::SetVoiceSetting(VoiceSettingChange::ShowMyOwnCamera(false)),
            ]
        )
    );
    for action in actions {
        user(&mut app, action);
    }
    assert!(
        app.machine
            .voice
            .settings
            .video
            .skip_hide_own_camera_confirm
    );
    // From now on, off hides at once.
    told(&mut local, &app, Message::SetShowOwnCamera(true));
    assert_eq!(
        told(&mut local, &app, Message::SetShowOwnCamera(false)),
        [format!(
            "{:?}",
            UserAction::SetVoiceSetting(VoiceSettingChange::ShowMyOwnCamera(false))
        )]
    );
    assert_eq!(local.call.hide_own_camera, None);

    // The modal's strings are the original's.
    assert_eq!(hide_own_camera::TITLE, "Hide your own camera?");
    assert_eq!(
        hide_own_camera::DESCRIPTION,
        "Turning this off only hides your camera from your own view. Others in the call can \
         still see your camera feed."
    );
    assert_eq!(hide_own_camera::DONT_ASK, "Don't ask me again");
    assert_eq!(hide_own_camera::HIDE, "Hide");
    assert_eq!(hide_own_camera::CANCEL, "Cancel");
}

#[test]
fn hide_own_camera_modal_buttons() {
    let mut harness = Harness::sized(Size::new(1280.0, 720.0));
    let mut frame = harness.frame(hide_own_camera::over(
        iced::widget::Space::new()
            .width(iced::Fill)
            .height(iced::Fill)
            .into(),
        &hide_own_camera::State::default(),
        |message| message,
    ));
    let placed = harness.placed(&mut frame);
    let center = |label: &str| {
        placed
            .iter()
            .find(|(text, _)| text == label)
            .map(|(_, bounds)| bounds.center())
            .unwrap_or_else(|| panic!("{label}: {placed:?}"))
    };
    let (hide, cancel, dont_ask) = (
        center(hide_own_camera::HIDE),
        center(hide_own_camera::CANCEL),
        center(hide_own_camera::DONT_ASK),
    );
    assert_eq!(
        harness.click(&mut frame, hide, mouse::Button::Left),
        [hide_own_camera::Message::Hide]
    );
    assert_eq!(
        harness.click(&mut frame, cancel, mouse::Button::Left),
        [hide_own_camera::Message::Cancel]
    );
    assert_eq!(
        harness.click(&mut frame, dont_ask, mouse::Button::Left),
        [hide_own_camera::Message::DontAsk(true)]
    );
}

#[test]
fn rail_badge_camera() {
    let badge = |app: &App| {
        let guild = main::model(app)
            .guilds
            .into_iter()
            .find(|guild| guild.id == GUILD)
            .expect("Forked is in the rail");
        guild.voice
    };
    // Nobody in voice: no badge, whoever is online.
    assert_eq!(badge(&app_with_history(Vec::new())), None);
    let mut app = in_call();
    // Somebody in voice, no camera: the speaker badge (#1579).
    assert_eq!(badge(&app), Some(VoiceBadge::Voice));
    // ada's camera on: the camera badge.
    let mut state = voice_state(ADA, ADAS);
    state["self_video"] = true.into();
    voice_update(&mut app, state);
    assert_eq!(badge(&app), Some(VoiceBadge::Video));
    // Somebody shares: the screen share badge wins.
    bob_streams(&mut app);
    assert_eq!(badge(&app), Some(VoiceBadge::ScreenShare));
}

#[test]
fn tiles_open_the_participant_menu_on_right_click() {
    let mut app = in_call();
    enter_without_camera(&mut app, ADA, ADAS);
    let call = call_model(&app);
    let media = flaxative_ui::screens::main::media::State::default();
    let state = call::State::default();
    let mut harness = Harness::sized(Size::new(1280.0, 720.0));
    let mut frame = harness.frame(call::view(&call, &media, &state));
    // The grid of two in a 1280 × 720 view: ada's tile is the left one (by name).
    let hits = harness.click(&mut frame, Point::new(320.0, 300.0), mouse::Button::Right);
    assert!(
        hits.iter().any(|hit| matches!(
            hit,
            Message::OpenParticipantMenu { user_id, connection_id, .. }
                if *user_id == Snowflake(ADA) && connection_id == ADAS
        )),
        "{hits:?}"
    );
    // The menu it opens is the call tile's: "Show non-video participants" at its end.
    let mut local = Local::default();
    main::update(&mut local, main::Message::Call(hits[0].clone()), &app);
    let menu = local.participant_menu.as_ref().expect("the menu is open");
    assert_eq!(menu.surface, participant_menu::Surface::CallTile);
}
