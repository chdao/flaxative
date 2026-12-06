//! Camera video in the participant tiles (Camera plan, Task 13; spec §9, §10.2): the five
//! drawn states of `tile_camera`, the own tile mirrored by the widget, the "⋯" button on
//! others' video tiles, "Show camera" on the hidden own tile, and the `SetShown` the call
//! view sends for the camera tiles it draws. The store is driven through `App::apply` with
//! the fixtures; the widgets run through iced's widget protocol with the software renderer.
//! No camera is opened: the pictures are `TestPattern::camera` frames put on a `FrameBus`.

use std::collections::BTreeSet;
use std::time::Instant;

use fluxer_core::voice::camera::{CameraAction, CameraVideoKey, TileCamera};
use fluxer_core::voice::{TrackSource, VoiceEvent, VoiceSettingChange};
use fluxer_core::{App, CoreEvent, UserAction};
use fluxer_proto::{GatewayEvent, Snowflake};
use fluxer_ui::screens::main::call::{self, CallViewModel, Message, tile};
use fluxer_ui::screens::main::media;
use fluxer_ui::theme::Theme;
use fluxer_video::pattern::{TestPattern, is_mirrored};
use fluxer_video::{FrameBus, VideoFrame, VideoKey};
use iced::widget::container;
use iced::{Event, Point, Size, mouse, window};
use serde_json::Value;

mod common;
mod headless;
use common::voice_update;
use common::{ADA, BOB, CHARLIE, GENERAL, GUILD, HANGOUT, app_with_history, user, voice_state};
use headless::Harness;

/// The connection id of `fixtures/gateway/voice_server_update.json`.
const MINE: &str = "amber-kestrel";
const ADAS: &str = "brisk-marten";
const BOBS: &str = "quiet-otter";
/// Where the cursor rests while a frame is drawn: on nothing.
const AWAY: Point = Point::new(899.0, 599.0);
/// Where a tile is drawn in the harness, and its size.
const AT: f32 = 40.0;
const TILE: (f32, f32) = (320.0, 180.0);

fn room(app: &mut App, event: VoiceEvent) {
    app.apply(CoreEvent::Voice(event));
}

fn identity(user: u64, connection: &str) -> String {
    format!("user_{user}_{connection}")
}

fn cam_sid(connection: &str) -> String {
    format!("TR_cam_{connection}")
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
    room(&mut app, VoiceEvent::Connected);
    voice_update(&mut app, voice_state(CHARLIE, MINE));
    user(&mut app, UserAction::SelectChannel(HANGOUT));
    app
}

/// `user` enters #Hangout as `connection` with the camera on: the voice state says
/// `self_video`, the room announces the camera publication.
fn enter_with_camera(app: &mut App, user: u64, connection: &str) {
    let mut state = voice_state(user, connection);
    state["self_video"] = true.into();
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
            sid: cam_sid(connection),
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

/// The first frame of `connection`'s camera reached the bus (and the store heard of it).
fn first_frame(app: &mut App, bus: &FrameBus, user: u64, connection: &str) {
    bus.publish(
        VideoKey::Remote {
            sid: cam_sid(connection),
        },
        TestPattern::camera(640, 360).frame(3),
    );
    room(
        app,
        VoiceEvent::VideoFrameInfo {
            identity: identity(user, connection),
            sid: cam_sid(connection),
            width: 640,
            height: 360,
        },
    );
}

fn own_camera_on(app: &mut App, bus: &FrameBus) {
    let mut state = voice_state(CHARLIE, MINE);
    state["self_video"] = true.into();
    voice_update(app, state);
    bus.publish(
        VideoKey::LocalCamera,
        TestPattern::camera(640, 360).frame(1),
    );
}

fn shown(app: &mut App, connections: &[&str]) {
    user(
        app,
        UserAction::Camera(CameraAction::SetShown(
            connections.iter().map(|&c| c.to_owned()).collect(),
        )),
    );
}

fn call_model(app: &App) -> call::CallModel {
    match call::model(app) {
        Some(CallViewModel::Call(model)) => model,
        other => panic!("expected the call view, got {other:?}"),
    }
}

fn tile_of(app: &App, connection: &str) -> tile::TileModel {
    call_model(app)
        .tiles
        .into_iter()
        .find(|tile| tile.connection_id == connection)
        .expect("a tile")
}

fn face() -> tile::Face {
    tile::Face {
        avatar: fluxer_ui::widgets::avatar::Source::Default(0),
        effect: None,
    }
}

fn tile_frame<'a>(
    harness: &mut Harness,
    model: &tile::TileModel,
    bus: &'a FrameBus,
) -> headless::Frame<'a, Message> {
    harness.frame(container(tile::view(model, face(), bus, TILE.0, TILE.1)).padding(AT))
}

/// The tile's pixels as a frame `fluxer_video::pattern` can read.
fn tile_picture(pixels: &[u8]) -> VideoFrame {
    let (width, height) = (TILE.0 as usize, TILE.1 as usize);
    let stride = headless::SIZE.width as usize * 4;
    let mut data = Vec::with_capacity(width * height * 4);
    for y in 0..height {
        let start = (AT as usize + y) * stride + AT as usize * 4;
        data.extend_from_slice(&pixels[start..start + width * 4]);
    }
    VideoFrame::rgba(width as u32, height as u32, 0, data)
}

fn redraw() -> Event {
    Event::Window(window::Event::RedrawRequested(Instant::now()))
}

/// What the call view drawn at `size` with `state` publishes on its next redraw.
fn published(app: &App, local: &media::State, state: &call::State, size: Size) -> Vec<Message> {
    let mut harness = Harness::sized(size);
    let model = call_model(app);
    let mut frame = harness.frame(call::view(&model, local, state));
    harness.event(&mut frame, AWAY, &redraw())
}

fn shown_sets(messages: &[Message]) -> Vec<BTreeSet<String>> {
    messages
        .iter()
        .filter_map(|message| match message {
            Message::ShownCameras(set) => Some(set.iter().cloned().collect()),
            _ => None,
        })
        .collect()
}

/// The connections of a `SetShown`, `None` for anything else.
fn set_shown(action: Option<UserAction>) -> Option<Vec<String>> {
    match action {
        Some(UserAction::Camera(CameraAction::SetShown(connections))) => Some(connections),
        _ => None,
    }
}

fn set(connections: &[&str]) -> BTreeSet<String> {
    connections.iter().map(|&c| c.to_owned()).collect()
}

#[test]
fn tile_state_per_tile_camera() {
    let mut app = in_call();
    let bus = FrameBus::new();
    enter_without_camera(&mut app, BOB, BOBS);
    assert_eq!(tile_of(&app, BOBS).camera, TileCamera::None);
    assert_eq!(tile_of(&app, MINE).camera, TileCamera::None);

    // A camera announced, not received yet: "Camera loading".
    enter_with_camera(&mut app, ADA, ADAS);
    assert_eq!(tile_of(&app, ADAS).camera, TileCamera::Loading);
    // Shown, received, the first frame in: the picture, not mirrored.
    shown(&mut app, &[ADAS]);
    first_frame(&mut app, &bus, ADA, ADAS);
    assert_eq!(
        tile_of(&app, ADAS).camera,
        TileCamera::Video {
            key: CameraVideoKey::Remote { sid: cam_sid(ADAS) },
            mirrored: false,
        }
    );
    // "Disable video locally".
    user(
        &mut app,
        UserAction::Camera(CameraAction::SetDisabledLocally {
            connection_id: ADAS.to_owned(),
            disabled: true,
        }),
    );
    assert_eq!(tile_of(&app, ADAS).camera, TileCamera::DisabledLocally);

    // The own camera: mirrored with "Mirror camera" (on by default), hidden with "Show my
    // own camera" off.
    own_camera_on(&mut app, &bus);
    assert_eq!(
        tile_of(&app, MINE).camera,
        TileCamera::Video {
            key: CameraVideoKey::LocalCamera,
            mirrored: true,
        }
    );
    user(
        &mut app,
        UserAction::SetVoiceSetting(VoiceSettingChange::ShowMyOwnCamera(false)),
    );
    assert_eq!(tile_of(&app, MINE).camera, TileCamera::Hidden);
}

#[test]
fn video_tiles_draw_the_picture_mirrored_only_for_the_own() {
    let mut app = in_call();
    let bus = FrameBus::new();
    enter_with_camera(&mut app, ADA, ADAS);
    shown(&mut app, &[ADAS]);
    first_frame(&mut app, &bus, ADA, ADAS);
    own_camera_on(&mut app, &bus);
    let mut harness = Harness::new();

    let theirs = tile_frame(&mut harness, &tile_of(&app, ADAS), &bus);
    let pixels = harness.draw(&theirs, AWAY, "camera_tile_theirs");
    assert_eq!(is_mirrored(&tile_picture(&pixels)), Some(false));

    let mine = tile_frame(&mut harness, &tile_of(&app, MINE), &bus);
    let pixels = harness.draw(&mine, AWAY, "camera_tile_mine");
    assert_eq!(is_mirrored(&tile_picture(&pixels)), Some(true));

    // "Mirror camera" off: the own picture as it is sent.
    user(
        &mut app,
        UserAction::SetVoiceSetting(VoiceSettingChange::MirrorCamera(false)),
    );
    let mine = tile_frame(&mut harness, &tile_of(&app, MINE), &bus);
    let pixels = harness.draw(&mine, AWAY, "camera_tile_mine_plain");
    assert_eq!(is_mirrored(&tile_picture(&pixels)), Some(false));
}

#[test]
fn hidden_own_tile_offers_show_camera() {
    let mut app = in_call();
    let bus = FrameBus::new();
    own_camera_on(&mut app, &bus);
    user(
        &mut app,
        UserAction::SetVoiceSetting(VoiceSettingChange::ShowMyOwnCamera(false)),
    );
    let mut harness = Harness::new();
    let mut frame = tile_frame(&mut harness, &tile_of(&app, MINE), &bus);
    let placed = harness.placed(&mut frame);
    let texts: Vec<&str> = placed.iter().map(|(text, _)| text.as_str()).collect();
    assert!(texts.contains(&tile::CAMERA_HIDDEN), "{texts:?}");
    let (_, button) = placed
        .iter()
        .find(|(text, _)| text == tile::SHOW_CAMERA)
        .expect("\"Show camera\"");
    let clicked = harness.click(&mut frame, button.center(), mouse::Button::Left);
    assert_eq!(clicked, [Message::ShowOwnCamera]);
    assert!(matches!(
        Message::ShowOwnCamera.into_action(),
        Some(UserAction::SetVoiceSetting(
            VoiceSettingChange::ShowMyOwnCamera(true)
        ))
    ));
}

#[test]
fn others_video_tile_has_the_participant_menu_button() {
    let mut app = in_call();
    let bus = FrameBus::new();
    enter_with_camera(&mut app, ADA, ADAS);
    shown(&mut app, &[ADAS]);
    first_frame(&mut app, &bus, ADA, ADAS);
    own_camera_on(&mut app, &bus);
    let mut harness = Harness::new();

    // The "⋯" sits first in the name plate, bottom left.
    let at = Point::new(
        AT + tile::MENU_BUTTON_CENTER.x,
        AT + TILE.1 - tile::MENU_BUTTON_CENTER.y,
    );
    let mut theirs = tile_frame(&mut harness, &tile_of(&app, ADAS), &bus);
    let clicked = harness.click(&mut theirs, at, mouse::Button::Left);
    assert!(
        matches!(
            clicked.as_slice(),
            [Message::OpenParticipantMenu { user_id, connection_id, .. }]
                if *user_id == Snowflake(ADA) && connection_id == ADAS
        ),
        "{clicked:?}"
    );
    assert!(
        Message::OpenParticipantMenu {
            user_id: Snowflake(ADA),
            connection_id: ADAS.to_owned(),
            position: Point::ORIGIN,
        }
        .into_action()
        .is_none(),
        "the menu is view state"
    );

    // Not on the own tile.
    let mut mine = tile_frame(&mut harness, &tile_of(&app, MINE), &bus);
    assert!(harness.click(&mut mine, at, mouse::Button::Left).is_empty());
}

#[test]
fn disabled_locally_draws_the_slashed_camera_over_the_avatar() {
    let mut app = in_call();
    let bus = FrameBus::new();
    enter_with_camera(&mut app, ADA, ADAS);
    user(
        &mut app,
        UserAction::Camera(CameraAction::SetDisabledLocally {
            connection_id: ADAS.to_owned(),
            disabled: true,
        }),
    );
    let mut harness = Harness::new();
    let frame = tile_frame(&mut harness, &tile_of(&app, ADAS), &bus);
    let pixels = harness.draw(&frame, AWAY, "camera_tile_disabled_locally");
    // The 24 px icon in the middle is `--status-danger`.
    let danger = Theme::DARK.colors().status_danger.into_rgba8();
    let found = (-12..=12).any(|dy: i32| {
        (-12..=12).any(|dx: i32| {
            let x = (AT + TILE.0 / 2.0) as i32 + dx;
            let y = (AT + TILE.1 / 2.0) as i32 + dy;
            let [r, g, b, _] = headless::pixel(&pixels, x as usize, y as usize);
            r.abs_diff(danger[0]) < 24 && g.abs_diff(danger[1]) < 24 && b.abs_diff(danger[2]) < 24
        })
    });
    assert!(found, "no danger-coloured icon in the middle of the tile");
}

#[test]
fn set_shown_follows_visible_tiles() {
    let mut app = in_call();
    enter_with_camera(&mut app, ADA, ADAS);
    enter_with_camera(&mut app, BOB, BOBS);
    let media = media::State::default();
    let mut state = call::State::default();
    state.on_screen = true;

    // Every tile fits: both cameras.
    let big = Size::new(1280.0, 720.0);
    let messages = published(&app, &media, &state, big);
    assert_eq!(shown_sets(&messages), [set(&[ADAS, BOBS])]);

    // Once told, the same layout says nothing more.
    let told = match messages.into_iter().next() {
        Some(Message::ShownCameras(told)) => told,
        other => panic!("expected ShownCameras, got {other:?}"),
    };
    assert_eq!(
        set_shown(state.report_cameras(told.clone())),
        Some(told.clone())
    );
    assert!(state.report_cameras(told).is_none(), "told once");
    assert!(published(&app, &media, &state, big).is_empty());

    // A window where one tile of the three fits: that one's camera, if it is not the own.
    let small = Size::new(400.0, 200.0 + call::BAR_ROOM);
    let fits = call::grid::shown_cameras(&call_model(&app), Size::new(400.0, 200.0), false);
    assert!(fits.len() <= 1, "{fits:?}");
    assert_eq!(
        shown_sets(&published(&app, &media, &state, small)),
        [fits.iter().cloned().collect::<BTreeSet<String>>()]
    );

    // A camera turned off leaves the set.
    let mut off = voice_state(BOB, BOBS);
    off["self_video"] = false.into();
    voice_update(&mut app, off);
    room(
        &mut app,
        VoiceEvent::TrackUnpublished {
            identity: identity(BOB, BOBS),
            sid: cam_sid(BOBS),
        },
    );
    assert_eq!(
        shown_sets(&published(&app, &media, &state, big)),
        [set(&[ADAS])]
    );

    // One message per layout pass, however many redraws.
    let mut harness = Harness::sized(big);
    let model = call_model(&app);
    let mut frame = harness.frame(call::view(&model, &media, &state));
    assert_eq!(harness.event(&mut frame, AWAY, &redraw()).len(), 1);
    assert!(harness.event(&mut frame, AWAY, &redraw()).is_empty());
}

#[test]
fn set_shown_empty_when_call_view_hidden() {
    let mut app = in_call();
    enter_with_camera(&mut app, ADA, ADAS);
    let media = media::State::default();
    let mut state = call::State::default();
    state.on_screen = true;
    let told = vec![ADAS.to_owned()];
    assert!(state.report_cameras(told.clone()).is_some());
    // On screen: nothing to take back.
    assert!(call::hide_cameras(&mut state, &app).is_none());

    // The window hidden: nothing is drawn, nothing is shown, and the view draws no report.
    state.on_screen = false;
    assert_eq!(
        set_shown(call::hide_cameras(&mut state, &app)),
        Some(Vec::new())
    );
    assert!(call::hide_cameras(&mut state, &app).is_none(), "told once");
    assert!(published(&app, &media, &state, Size::new(1280.0, 720.0)).is_empty());

    // Shown again: the view tells the set anew.
    state.on_screen = true;
    assert_eq!(
        shown_sets(&published(&app, &media, &state, Size::new(1280.0, 720.0))),
        [set(&[ADAS])]
    );
    assert!(state.report_cameras(told.clone()).is_some());

    // The compact call over the chat keeps its avatars: no camera is shown.
    state.chat_open = true;
    assert_eq!(
        set_shown(call::hide_cameras(&mut state, &app)),
        Some(Vec::new())
    );
    state.chat_open = false;
    assert!(state.report_cameras(told).is_some());

    // Another channel selected.
    user(&mut app, UserAction::SelectChannel(GENERAL));
    assert_eq!(
        set_shown(call::hide_cameras(&mut state, &app)),
        Some(Vec::new())
    );
    assert!(call::hide_cameras(&mut state, &app).is_none(), "told once");
}

#[test]
fn own_camera_never_in_shown() {
    let mut app = in_call();
    let bus = FrameBus::new();
    own_camera_on(&mut app, &bus);
    enter_with_camera(&mut app, ADA, ADAS);
    let media = media::State::default();
    let mut state = call::State::default();
    state.on_screen = true;
    let sets = shown_sets(&published(&app, &media, &state, Size::new(1280.0, 720.0)));
    assert_eq!(sets, [set(&[ADAS])]);
    // The own camera alone: nothing to tell.
    let mut app = in_call();
    own_camera_on(&mut app, &bus);
    assert!(published(&app, &media, &state, Size::new(1280.0, 720.0)).is_empty());
}

/// Stream details (#1166): a tile showing a received camera has the info mark of that video,
/// shown on hover; a tile still loading, and the own camera before the room confirmed it,
/// have none.
#[test]
fn a_camera_tile_has_the_info_mark() {
    use fluxer_core::voice::details::DetailsTarget;
    use fluxer_ui::screens::main::call::stream_details;

    let mut app = in_call();
    let bus = FrameBus::new();
    enter_with_camera(&mut app, ADA, ADAS);
    assert_eq!(tile_of(&app, ADAS).details, None, "loading");
    shown(&mut app, &[ADAS]);
    first_frame(&mut app, &bus, ADA, ADAS);
    let target = DetailsTarget::Remote { sid: cam_sid(ADAS) };
    let tile = tile_of(&app, ADAS);
    assert_eq!(tile.details.as_ref(), Some(&target));
    assert!(!tile.details_open);

    // Top left, on hover: a click there names the video.
    let mut harness = Harness::new();
    let mut toggles = Vec::new();
    for (x, y) in [(10.0, 10.0), (16.0, 16.0), (20.0, 14.0)] {
        let mut frame = harness.frame(tile::view(&tile, face(), &bus, 320.0, 180.0));
        for message in harness.click(&mut frame, Point::new(x, y), mouse::Button::Left) {
            if let Message::Details(stream_details::Message::Toggle { target, .. }) = message {
                toggles.push(target);
            }
        }
    }
    assert_eq!(toggles, [target.clone(), target.clone(), target.clone()]);

    user(&mut app, UserAction::OpenStreamDetails(target.clone()));
    assert!(tile_of(&app, ADAS).details_open);

    // The own camera, on in its voice state but not published by the room yet: no mark.
    own_camera_on(&mut app, &bus);
    assert_eq!(tile_of(&app, MINE).details, None);
}

/// #998 (row 32): every tile of others in the grid has the "⋯", a camera on or not
/// (`isGridTile && !isLocalParticipant`); the focus layout's tiles have none.
#[test]
fn others_tiles_in_the_grid_have_the_menu_button_without_a_picture() {
    let mut app = in_call();
    let bus = FrameBus::new();
    enter_with_camera(&mut app, ADA, ADAS);
    let theirs = tile_of(&app, ADAS);
    assert!(
        !matches!(theirs.camera, tile::TileCamera::Video { .. }),
        "no picture yet: {:?}",
        theirs.camera
    );
    let at = Point::new(
        AT + tile::MENU_BUTTON_CENTER.x,
        AT + TILE.1 - tile::MENU_BUTTON_CENTER.y,
    );
    let mut harness = Harness::new();
    let mut grid = tile_frame(&mut harness, &theirs, &bus);
    assert!(
        matches!(
            harness.click(&mut grid, at, mouse::Button::Left).as_slice(),
            [Message::OpenParticipantMenu { .. }]
        ),
        "the grid tile's button"
    );
    let mut focus = harness
        .frame(container(tile::view_in(&theirs, face(), &bus, TILE.0, TILE.1, false)).padding(AT));
    assert!(
        harness
            .click(&mut focus, at, mouse::Button::Left)
            .is_empty(),
        "no button in the focus layout"
    );
}

/// A tile without a camera is the participant's colour dimmed by 12 % behind the avatar
/// (`VoiceParticipantTile.tsx:640-654`, `dimColor`; #212).
#[test]
fn tile_background_is_the_dimmed_avatar_colour() {
    let mut app = in_call();
    enter_without_camera(&mut app, BOB, "conn-b");
    let tile = tile_of(&app, "conn-b");
    assert_eq!(
        tile.placeholder,
        fluxer_core::selectors::profile::placeholder_avatar_color(app.users.get(Snowflake(BOB)))
    );
    // `rgb(r × 0.88, g × 0.88, b × 0.88)`, rounded.
    assert_eq!(
        tile::placeholder_background(0x0046_41d9),
        iced::Color::from_rgb8(62, 57, 191)
    );
    assert_eq!(
        tile::placeholder_background(0x00ff_ffff),
        iced::Color::from_rgb8(224, 224, 224)
    );
}
