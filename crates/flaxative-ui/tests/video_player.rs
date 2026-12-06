//! The video player (Text chat 67, spec §19): the inline and lightbox player's controls in
//! the original's order and words (`VideoPlayer.tsx` and its `Media*` components), seeking on
//! the progress bar, the volume sent on release, the playback rate, the idle hiding of the
//! controls, the keyboard (`useMediaKeyboard.ts`), fullscreen, and the poster, spinner,
//! replay and failure states. The store is driven through `App::apply`; the widgets run
//! through iced's widget protocol with the software renderer.

use std::time::Duration;

use flaxative_core::chat::video::{
    MediaEvent, PlayerId, VideoError, VideoPlayerModel, VideoState, VideoTarget,
};
use flaxative_core::selectors::{format_media_time, video_player};
use flaxative_core::{App, CoreEvent, Effect, UserAction};
use flaxative_ui::widgets::video_player::controls::{self, Control};
use flaxative_ui::widgets::video_player::keyboard::{self, Shortcut};
use flaxative_ui::widgets::video_player::{
    self, CONTROLS_AUTOHIDE_DELAY, CONTROLS_AUTOHIDE_FULLSCREEN_DELAY, Message, OPEN_IN_BROWSER,
    PlayerLocal, Players, TileState, progress, volume,
};
use flaxative_video::FrameBus;
use fluxer_proto::{Message as ProtoMessage, Snowflake};
use iced::keyboard::key::Code;
use iced::{Point, Size, mouse};
use serde_json::{Value, json};

mod common;
mod headless;
use common::app_with_history;
use headless::Harness;

/// `UserAction` has no `PartialEq`: actions are compared through `Debug`.
macro_rules! assert_same {
    ($a:expr, $b:expr $(,)?) => {
        assert_eq!(format!("{:?}", $a), format!("{:?}", $b))
    };
    ($a:expr, $b:expr, $($arg:tt)+) => {
        assert_eq!(format!("{:?}", $a), format!("{:?}", $b), $($arg)+)
    };
}

const HISTORY: &str = include_str!("../../../fixtures/textchat/history.json");
/// The message of `textchat/history.json` with `composer.mp4`.
const VIDEO_MESSAGE: Snowflake = Snowflake(1_554_253_271_554_588_672);
const VIDEO_ATTACHMENT: Snowflake = Snowflake(1_554_253_267_360_284_672);
const TARGET: VideoTarget = VideoTarget::Attachment {
    message_id: VIDEO_MESSAGE,
    attachment_id: VIDEO_ATTACHMENT,
};
/// The player the size of a single attachment.
const SIZE: Size = Size::new(550.0, 309.0);

fn showcase(id: Snowflake) -> ProtoMessage {
    let history: Value = serde_json::from_str(HISTORY).expect("the textchat history");
    let value = history["messages"]
        .as_array()
        .expect("messages")
        .iter()
        .find(|message| message["id"] == json!(id.0.to_string()))
        .expect("the showcase message")
        .clone();
    serde_json::from_value(value).expect("a message")
}

fn user(app: &mut App, action: UserAction) -> Vec<Effect> {
    app.apply(CoreEvent::User(action))
}

/// #general with the video message, and its player opened and reported open: 3:20 long.
fn playing() -> (App, PlayerId) {
    let mut app = app_with_history(vec![showcase(VIDEO_MESSAGE)]);
    user(&mut app, UserAction::PlayVideo(TARGET));
    let id = video_player(&app, &TARGET).expect("a player").id;
    app.apply(CoreEvent::Media(MediaEvent::Opened {
        id,
        duration: Some(Duration::from_secs(200)),
        width: 1280,
        height: 720,
        has_audio: true,
    }));
    (app, id)
}

fn model(app: &App) -> VideoPlayerModel {
    video_player(app, &TARGET).expect("the player")
}

fn local_at(now: Duration) -> PlayerLocal {
    PlayerLocal {
        now,
        ..PlayerLocal::default()
    }
}

#[test]
fn controls_order_and_strings_match_the_original() {
    let (app, _) = playing();
    let model = model(&app);
    // `VideoPlayer.tsx`: the progress bar on top, then play/pause, the vertical volume, the
    // time; the rate and fullscreen on the right. No picture-in-picture (spec §19.5).
    assert_eq!(
        controls::controls(&model, SIZE.width),
        vec![
            Control::Progress,
            Control::PlayPause { label: "Pause" },
            Control::Volume { label: "Mute" },
            Control::Time {
                text: "0:00 / 3:20".to_owned()
            },
            Control::Rate {
                text: "1x".to_owned(),
                tooltip: "Playback speed"
            },
            Control::Fullscreen {
                label: "Enter fullscreen"
            },
        ]
    );
    // Below `VIDEO_BREAKPOINTS.SMALL` (240 px) the time and the rate go.
    assert_eq!(
        controls::controls(&model, 200.0),
        vec![
            Control::Progress,
            Control::PlayPause { label: "Pause" },
            Control::Volume { label: "Mute" },
            Control::Fullscreen {
                label: "Enter fullscreen"
            },
        ]
    );
    let paused = VideoPlayerModel {
        state: VideoState::Paused,
        muted: true,
        fullscreen: true,
        rate: 1.5,
        ..model
    };
    let labels = controls::controls(&paused, SIZE.width);
    assert!(labels.contains(&Control::PlayPause { label: "Play" }));
    assert!(labels.contains(&Control::Volume { label: "Unmute" }));
    assert!(labels.contains(&Control::Fullscreen {
        label: "Exit fullscreen"
    }));
    assert!(labels.contains(&Control::Rate {
        text: "1.5x".to_owned(),
        tooltip: "Playback speed"
    }));
    assert_eq!(
        (video_player::VIDEO, video_player::PLAY_VIDEO),
        ("Video", "Play video")
    );
}

#[test]
fn progress_click_seeks_to_the_fraction() {
    let duration = Some(Duration::from_secs(200));
    assert_eq!(
        progress::time_at(137.5, 550.0, duration),
        Some(Duration::from_secs(50))
    );
    // Clamped to the bar; nothing to seek without a duration.
    assert_eq!(
        progress::time_at(-10.0, 550.0, duration),
        Some(Duration::ZERO)
    );
    assert_eq!(
        progress::time_at(900.0, 550.0, duration),
        Some(Duration::from_secs(200))
    );
    assert_eq!(progress::time_at(10.0, 550.0, None), None);
    assert_eq!(progress::time_at(10.0, 0.0, duration), None);

    // A press on the bar seeks there through the store.
    let (app, id) = playing();
    let mut players = Players::default();
    let actions = players.update(
        Message::SeekPress {
            id,
            to: Duration::from_secs(50),
        },
        &app,
    );
    assert_same!(
        actions,
        vec![UserAction::SeekVideo {
            id,
            to: Duration::from_secs(50)
        }]
    );
    // A drag moves the thumb and seeks where it is let go.
    players.update(
        Message::SeekDrag {
            id,
            to: Duration::from_secs(80),
        },
        &app,
    );
    assert_eq!(players.local(id).seek_drag, Some(Duration::from_secs(80)));
    assert_same!(
        players.update(Message::SeekRelease(id), &app),
        vec![UserAction::SeekVideo {
            id,
            to: Duration::from_secs(80)
        }]
    );
    assert_eq!(players.local(id).seek_drag, None);
}

#[test]
fn progress_hover_shows_the_time() {
    let (app, id) = playing();
    let mut players = Players::default();
    players.update(
        Message::SeekHover {
            id,
            hover: Some((275.0, Duration::from_secs(100))),
        },
        &app,
    );
    assert_eq!(
        progress::hover_text(&players.local(id)),
        Some("1:40".to_owned())
    );
    players.update(Message::SeekHover { id, hover: None }, &app);
    assert_eq!(progress::hover_text(&players.local(id)), None);
    assert_eq!(
        progress::fraction(Duration::from_secs(50), Some(Duration::from_secs(200))),
        0.25
    );
    assert_eq!(progress::fraction(Duration::from_secs(5), None), 0.0);
}

#[test]
fn volume_slider_sends_on_release() {
    let (app, id) = playing();
    let mut players = Players::default();
    // Dragging only moves the slider.
    assert!(
        players
            .update(Message::VolumeDraft { id, volume: 0.4 }, &app)
            .is_empty()
    );
    assert_eq!(players.local(id).volume_draft, Some(0.4));
    assert_eq!(
        volume::shown(&model(&app), &players.local(id)),
        (0.4, false)
    );
    // Letting go sends it.
    assert_same!(
        players.update(Message::VolumeRelease(id), &app),
        vec![UserAction::SetMediaVolume(0.4)]
    );
    assert_eq!(players.local(id).volume_draft, None);
    // Nothing dragged, nothing sent.
    assert!(players.update(Message::VolumeRelease(id), &app).is_empty());
}

#[test]
fn mute_button_toggles() {
    let (mut app, id) = playing();
    let mut players = Players::default();
    let actions = players.update(Message::ToggleMute(id), &app);
    assert_same!(actions, vec![UserAction::ToggleMediaMute]);
    for action in actions {
        user(&mut app, action);
    }
    assert!(model(&app).muted);
    assert_eq!(
        volume::icon(model(&app).volume, model(&app).muted),
        flaxative_ui::theme::icons::IconName::SpeakerX
    );
    // `getVolumeIcon`: the speaker by thirds.
    use flaxative_ui::theme::icons::IconName;
    assert_eq!(volume::icon(0.0, false), IconName::SpeakerX);
    assert_eq!(volume::icon(0.2, false), IconName::SpeakerNone);
    assert_eq!(volume::icon(0.5, false), IconName::SpeakerLow);
    assert_eq!(volume::icon(0.9, false), IconName::SpeakerHigh);
}

#[test]
fn rate_button_cycles() {
    let (mut app, id) = playing();
    let mut players = Players::default();
    let mut seen = Vec::new();
    for _ in 0..4 {
        let actions = players.update(Message::CycleRate(id), &app);
        assert_same!(actions, vec![UserAction::CycleVideoRate(id)]);
        for action in actions {
            user(&mut app, action);
        }
        seen.push(controls::rate_text(model(&app).rate));
    }
    assert_eq!(seen, ["1.5x", "2x", "0.75x", "1x"]);
}

#[test]
fn time_display_uses_format_media_time() {
    let (mut app, id) = playing();
    app.apply(CoreEvent::Media(MediaEvent::Position {
        id,
        position: Duration::from_secs(65),
    }));
    let model = model(&app);
    let time = controls::controls(&model, SIZE.width)
        .into_iter()
        .find_map(|control| match control {
            Control::Time { text } => Some(text),
            _ => None,
        })
        .expect("the time display");
    assert_eq!(time, format_media_time(model.position, model.duration));
    assert_eq!(time, "1:05 / 3:20");
}

#[test]
fn controls_hide_after_idle_while_playing() {
    let (app, id) = playing();
    let model = model(&app);
    assert_eq!(
        (CONTROLS_AUTOHIDE_DELAY, CONTROLS_AUTOHIDE_FULLSCREEN_DELAY),
        (Duration::from_millis(3000), Duration::from_millis(1000))
    );
    let mut players = Players::default();
    players.now = Duration::from_secs(10);
    players.update(Message::Pointer { id, inside: true }, &app);
    // Just moved: shown; three seconds idle: hidden; moving again: shown.
    assert!(controls::visible(&model, &players.local(id)));
    players.now = Duration::from_millis(12_900);
    assert!(controls::visible(&model, &players.local(id)));
    players.now = Duration::from_millis(13_100);
    assert!(!controls::visible(&model, &players.local(id)));
    players.update(Message::Moved(id), &app);
    assert!(controls::visible(&model, &players.local(id)));
    // In fullscreen after one second.
    let fullscreen = VideoPlayerModel {
        fullscreen: true,
        ..model.clone()
    };
    players.now += Duration::from_millis(1100);
    assert!(!controls::visible(&fullscreen, &players.local(id)));
    // Leaving the player hides them while it plays.
    players.update(Message::Moved(id), &app);
    players.update(Message::Pointer { id, inside: false }, &app);
    assert!(!controls::visible(&model, &players.local(id)));
    // Paused: always shown.
    let paused = VideoPlayerModel {
        state: VideoState::Paused,
        ..model.clone()
    };
    assert!(controls::visible(&paused, &players.local(id)));
    // While seeking or setting the volume: shown.
    players.update(
        Message::SeekDrag {
            id,
            to: Duration::from_secs(1),
        },
        &app,
    );
    assert!(controls::visible(&model, &players.local(id)));
}

/// A key, what it types, its shortcut and what the store is told.
type KeyRow<'a> = (Code, Option<&'a str>, Option<Shortcut>, Option<UserAction>);

#[test]
fn keyboard_shortcuts_map_like_the_original() {
    let (app, id) = playing();
    let model = VideoPlayerModel {
        volume: 0.5,
        ..model(&app)
    };
    let table: Vec<KeyRow<'_>> = vec![
        (
            Code::Space,
            Some(" "),
            Some(Shortcut::TogglePlay),
            Some(UserAction::PauseVideo(id)),
        ),
        (
            Code::KeyK,
            Some("k"),
            Some(Shortcut::TogglePlay),
            Some(UserAction::PauseVideo(id)),
        ),
        (
            Code::MediaPlayPause,
            None,
            Some(Shortcut::TogglePlay),
            Some(UserAction::PauseVideo(id)),
        ),
        (
            Code::KeyJ,
            Some("j"),
            Some(Shortcut::SeekBy(-10_000)),
            Some(UserAction::SeekVideoBy { id, delta: -10_000 }),
        ),
        (
            Code::KeyL,
            Some("L"),
            Some(Shortcut::SeekBy(10_000)),
            Some(UserAction::SeekVideoBy { id, delta: 10_000 }),
        ),
        (
            Code::ArrowLeft,
            None,
            Some(Shortcut::SeekBy(-5_000)),
            Some(UserAction::SeekVideoBy { id, delta: -5_000 }),
        ),
        (
            Code::ArrowRight,
            None,
            Some(Shortcut::SeekBy(5_000)),
            Some(UserAction::SeekVideoBy { id, delta: 5_000 }),
        ),
        (
            Code::ArrowUp,
            None,
            Some(Shortcut::Volume(0.1)),
            Some(UserAction::SetMediaVolume(0.6)),
        ),
        (
            Code::ArrowDown,
            None,
            Some(Shortcut::Volume(-0.1)),
            Some(UserAction::SetMediaVolume(0.4)),
        ),
        (
            Code::KeyM,
            Some("m"),
            Some(Shortcut::ToggleMute),
            Some(UserAction::ToggleMediaMute),
        ),
        (
            Code::KeyF,
            Some("f"),
            Some(Shortcut::ToggleFullscreen),
            Some(UserAction::ToggleVideoFullscreen(id)),
        ),
        (
            Code::Digit0,
            Some("0"),
            Some(Shortcut::SeekPercent(0)),
            Some(UserAction::SeekVideoPercent { id, percent: 0 }),
        ),
        (
            Code::Digit7,
            Some("7"),
            Some(Shortcut::SeekPercent(70)),
            Some(UserAction::SeekVideoPercent { id, percent: 70 }),
        ),
        (
            Code::Home,
            None,
            Some(Shortcut::SeekPercent(0)),
            Some(UserAction::SeekVideoPercent { id, percent: 0 }),
        ),
        (
            Code::End,
            None,
            Some(Shortcut::SeekPercent(100)),
            Some(UserAction::SeekVideoPercent { id, percent: 100 }),
        ),
        (Code::KeyX, Some("x"), None, None),
        (Code::Enter, None, None, None),
    ];
    for (code, text, shortcut, action) in table {
        assert_eq!(keyboard::shortcut(code, text), shortcut, "{code:?}");
        assert_same!(
            shortcut.map(|shortcut| keyboard::action(shortcut, &model, TARGET)),
            action,
            "{code:?}"
        );
    }
    // Paused, the toggle plays; the volume stays within 0 to 1.
    let paused = VideoPlayerModel {
        state: VideoState::Paused,
        volume: 0.95,
        ..model
    };
    assert_same!(
        keyboard::action(Shortcut::TogglePlay, &paused, TARGET),
        UserAction::PlayVideo(TARGET)
    );
    assert_same!(
        keyboard::action(Shortcut::Volume(0.1), &paused, TARGET),
        UserAction::SetMediaVolume(1.0)
    );

    // The keys go to the focused player only: a click on it focuses it, the pointer passing
    // over does not, and it keeps the keys when the pointer leaves until a click elsewhere
    // (the original's `tabIndex`, #475).
    let mut players = Players::default();
    assert!(players.key(&app, Code::KeyK, Some("k")).is_none());
    players.update(Message::Pointer { id, inside: true }, &app);
    players.update(Message::Moved(id), &app);
    assert!(players.key(&app, Code::KeyK, Some("k")).is_none());
    players.update(Message::Focus(id), &app);
    assert!(players.local(id).focused);
    players.update(Message::Pointer { id, inside: false }, &app);
    assert_same!(
        players.key(&app, Code::KeyK, Some("k")),
        Some(UserAction::PauseVideo(id))
    );
    // Another player's blur leaves it alone; its own takes the keys away.
    players.update(Message::Blur(PlayerId(id.0 + 1)), &app);
    assert!(players.key(&app, Code::KeyK, Some("k")).is_some());
    players.update(Message::Blur(id), &app);
    assert!(players.key(&app, Code::KeyK, Some("k")).is_none());
    assert!(!players.local(id).focused);

    // The drawn player says so: a press on it focuses it; once focused, one elsewhere blurs.
    let mut harness = Harness::new();
    let bus = FrameBus::new();
    let mut frame = harness.frame(video_player::view(
        &crate::model(&app),
        &bus,
        None,
        SIZE,
        &local_at(Duration::ZERO),
    ));
    let clicked = harness.click(
        &mut frame,
        Point::new(SIZE.width / 2.0, SIZE.height / 3.0),
        mouse::Button::Left,
    );
    assert!(clicked.contains(&Message::Focus(id)), "{clicked:?}");
    let focused = PlayerLocal {
        focused: true,
        ..local_at(Duration::ZERO)
    };
    let mut frame = harness.frame(video_player::view(
        &crate::model(&app),
        &bus,
        None,
        SIZE,
        &focused,
    ));
    let clicked = harness.click(
        &mut frame,
        Point::new(SIZE.width + 50.0, SIZE.height + 50.0),
        mouse::Button::Left,
    );
    assert!(clicked.contains(&Message::Blur(id)), "{clicked:?}");
}

#[test]
fn fullscreen_button_sets_window_mode_and_escape_leaves() {
    let (mut app, id) = playing();
    let local = flaxative_ui::Local::default();
    assert!(!flaxative_ui::app::window_fullscreen(&app, &local));
    let mut players = Players::default();
    let actions = players.update(Message::ToggleFullscreen(id), &app);
    assert_same!(actions, vec![UserAction::ToggleVideoFullscreen(id)]);
    for action in actions {
        user(&mut app, action);
    }
    assert_eq!(video_player::fullscreen(&app), Some(TARGET));
    assert!(flaxative_ui::app::window_fullscreen(&app, &local));
    // Escape leaves it.
    let escape = Players::escape(&app).expect("Escape leaves fullscreen");
    assert_same!(escape, UserAction::ToggleVideoFullscreen(id));
    user(&mut app, escape);
    assert_eq!(video_player::fullscreen(&app), None);
    assert!(!flaxative_ui::app::window_fullscreen(&app, &local));
    assert!(Players::escape(&app).is_none());

    // The fullscreen button of the drawn player says so.
    let mut harness = Harness::new();
    let bus = FrameBus::new();
    let mut frame = harness.frame(video_player::view(
        &model(&app),
        &bus,
        None,
        SIZE,
        &local_at(Duration::ZERO),
    ));
    // The button is the last of the row, at the right end of the bar.
    let clicked = harness.click(
        &mut frame,
        Point::new(SIZE.width - 14.0, SIZE.height - 14.0),
        mouse::Button::Left,
    );
    assert!(
        clicked.contains(&Message::ToggleFullscreen(id)),
        "{clicked:?}"
    );
}

#[test]
fn video_tile_shows_poster_and_play_button() {
    assert_eq!(video_player::tile_state(None), TileState::Poster);
    let (mut app, id) = playing();
    assert_eq!(
        video_player::tile_state(Some(&model(&app))),
        TileState::Player
    );
    app.apply(CoreEvent::Media(MediaEvent::Failed {
        id,
        error: VideoError::Decode,
    }));
    assert_eq!(
        video_player::tile_state(Some(&model(&app))),
        TileState::Failed
    );
}

#[test]
fn play_button_sends_play_video() {
    let mut harness = Harness::new();
    let bus = FrameBus::new();
    let mut frame = harness.frame(video_player::tile(
        TARGET,
        None,
        &bus,
        None,
        SIZE,
        &PlayerLocal::default(),
        None,
    ));
    let clicked = harness.click(
        &mut frame,
        Point::new(SIZE.width / 2.0, SIZE.height / 2.0),
        mouse::Button::Left,
    );
    assert_eq!(clicked, vec![Message::Play(TARGET)]);
    let app = app_with_history(vec![showcase(VIDEO_MESSAGE)]);
    assert_same!(
        Players::default().update(Message::Play(TARGET), &app),
        vec![UserAction::PlayVideo(TARGET)]
    );
}

#[test]
fn existing_player_replaces_the_poster() {
    let (app, id) = playing();
    let mut harness = Harness::new();
    let bus = FrameBus::new();
    let model = model(&app);
    let mut frame = harness.frame(video_player::tile(
        TARGET,
        Some(&model),
        &bus,
        None,
        SIZE,
        &PlayerLocal::default(),
        None,
    ));
    // The player's time display, and a click on the picture pauses instead of opening.
    assert!(
        harness
            .texts(&mut frame)
            .contains(&"0:00 / 3:20".to_owned())
    );
    let clicked = harness.click(
        &mut frame,
        Point::new(SIZE.width / 2.0, SIZE.height / 3.0),
        mouse::Button::Left,
    );
    assert!(clicked.contains(&Message::TogglePlay(id)), "{clicked:?}");
    assert_same!(
        Players::default().update(Message::TogglePlay(id), &app),
        vec![UserAction::PauseVideo(id)]
    );
}

#[test]
fn buffering_shows_a_spinner() {
    let (mut app, id) = playing();
    assert!(!video_player::spinner_shown(&model(&app)));
    app.apply(CoreEvent::Media(MediaEvent::Buffering {
        id,
        buffering: true,
    }));
    assert!(video_player::spinner_shown(&model(&app)));
    let loading = VideoPlayerModel {
        state: VideoState::Loading,
        ..model(&app)
    };
    assert!(video_player::spinner_shown(&loading));
}

#[test]
fn ended_shows_replay() {
    let (mut app, id) = playing();
    app.apply(CoreEvent::Media(MediaEvent::Ended(id)));
    let ended = model(&app);
    // The play button, with the controls kept up.
    assert!(controls::controls(&ended, SIZE.width).contains(&Control::PlayPause { label: "Play" }));
    assert!(controls::visible(
        &ended,
        &local_at(Duration::from_secs(99))
    ));
    // Playing it again starts over.
    let mut players = Players::default();
    let actions = players.update(Message::TogglePlay(id), &app);
    assert_same!(actions, vec![UserAction::PlayVideo(TARGET)]);
    let effects = user(&mut app, UserAction::PlayVideo(TARGET));
    assert!(effects.iter().any(|effect| matches!(
        effect,
        Effect::Media(flaxative_core::chat::video::MediaCommand::Seek { to, .. }) if *to == Duration::ZERO
    )));
}

#[test]
fn failed_offers_open_in_browser() {
    let (mut app, id) = playing();
    app.apply(CoreEvent::Media(MediaEvent::Failed {
        id,
        error: VideoError::Unsupported,
    }));
    let model = model(&app);
    let mut harness = Harness::new();
    let bus = FrameBus::new();
    let url = "https://fluxer.forked.io/media/attachments/1/2/composer.mp4".to_owned();
    let mut frame = harness.frame(video_player::tile(
        TARGET,
        Some(&model),
        &bus,
        None,
        SIZE,
        &PlayerLocal::default(),
        Some(url.clone()),
    ));
    assert!(
        harness
            .texts(&mut frame)
            .contains(&OPEN_IN_BROWSER.to_owned())
    );
    let clicked = harness.click(
        &mut frame,
        Point::new(SIZE.width / 2.0, SIZE.height / 2.0),
        mouse::Button::Left,
    );
    assert_eq!(clicked, vec![Message::OpenInBrowser(url.clone())]);
    assert_same!(
        Players::default().update(Message::OpenInBrowser(url.clone()), &app),
        vec![UserAction::OpenUrl(url::Url::parse(&url).expect("a URL"))]
    );
}
