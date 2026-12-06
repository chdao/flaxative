//! Screen share in the channel sidebar and the guild rail (Screen share plan, Task 22; spec
//! §10 "Sidebar"): the LIVE badge at the end of a streaming participant's state icons, the
//! guild rail's voice badge while somebody in the guild streams, the hover card of a
//! streaming participant (its preview or "No preview yet", "Watch stream") and the double
//! click that watches. The store is driven through `App::apply` with the fixtures; the
//! widgets run through iced's widget protocol (layout, events, draw) with the software
//! renderer: no window, no GPU.
//!
//! The timing rules (hover delays, the double-click window) are also unit tests of `stream_hover`,
//! which run everywhere.

use std::time::{Duration, Instant};

use flaxative_core::selectors::{VoiceBadge, stream_of};
use flaxative_core::{ApiResult, App, CoreEvent, UserAction};
use flaxative_ui::Local;
use flaxative_ui::screens::main::call::{self, CallViewModel, focus};
use flaxative_ui::screens::main::stream_hover::{self, CardModel};
use flaxative_ui::screens::main::voice_participants::{self, ParticipantModel};
use flaxative_ui::screens::main::{self, Message};
use flaxative_ui::theme::Theme;
use flaxative_ui::widgets::live_badge::{self, LiveBadgeTone};
use flaxative_ui::widgets::voice_state_icons::{StateIcon, Tone};
use flaxative_video::pattern::TestPattern;
use flaxative_video::{FrameBus, VideoKey};
use fluxer_proto::Snowflake;
use fluxer_proto::stream::StreamKey;
use iced::widget::container;
use iced::{Event, Point, mouse, window};

mod common;
use common::{ADA, BOB, GUILD, HANGOUT, app_with_history, user, voice_state, voice_update};

mod headless;
use headless::{Harness, SIZE, pixel};

const ADA_ID: Snowflake = Snowflake(ADA);
const ADA_CONNECTION: &str = "amber-kestrel";

/// Nowhere near the sidebar.
const AWAY: Point = Point::new(880.0, 580.0);

/// Logged in as charlie, "Forked" selected, #general open.
fn app() -> App {
    app_with_history(Vec::new())
}

/// The basic scenario with ada in #Hangout sharing her screen (and bob there too).
fn streaming_app() -> (App, StreamKey) {
    let mut app = app();
    let mut ada = voice_state(ADA, ADA_CONNECTION);
    ada["self_stream"] = true.into();
    voice_update(&mut app, ada);
    voice_update(&mut app, voice_state(BOB, "quiet-otter"));
    let key = stream_of(&app, ADA_ID, ADA_CONNECTION).expect("ada's share has a key");
    (app, key)
}

/// The participants shown under #Hangout.
fn participants(app: &App, local: &Local) -> Vec<ParticipantModel> {
    voice_participants::channel(app, HANGOUT, &local.sidebar.voice).participants
}

fn ada(app: &App, local: &Local) -> ParticipantModel {
    participants(app, local)
        .into_iter()
        .find(|participant| participant.user_id == ADA_ID)
        .expect("ada is listed")
}

/// What `event` with the cursor at `at` publishes on the main screen of `app`.
fn event_at(
    harness: &mut Harness,
    app: &App,
    local: &Local,
    at: Point,
    events: &[Event],
) -> Vec<Message> {
    let model = main::model(app);
    let mut frame = harness.frame(main::view(&model, &main::RailModel::solo(app), local, app));
    let mut published = Vec::new();
    for event in events {
        published.extend(harness.event(&mut frame, at, event));
    }
    published
}

/// The cursor at `at` for longer than the hover card's delay.
fn hover_long(harness: &mut Harness, app: &App, local: &Local, at: Point) -> Vec<Message> {
    let model = main::model(app);
    let mut frame = harness.frame(main::view(&model, &main::RailModel::solo(app), local, app));
    let mut published = harness.event(
        &mut frame,
        at,
        &Event::Mouse(mouse::Event::CursorMoved { position: at }),
    );
    // The row's delay starts when it sees the move: the redraw's time is taken after it,
    // not before the frame is laid out, which under load can take longer than the margin
    // (#846).
    published.extend(harness.event(
        &mut frame,
        at,
        &Event::Window(window::Event::RedrawRequested(
            Instant::now() + stream_hover::OPEN_DELAY + Duration::from_millis(50),
        )),
    ));
    published
}

/// Where ada's row is in the sidebar: a point over it, found by hovering down the sidebar
/// until her hover card asks to open.
fn ada_row(harness: &mut Harness, app: &App, local: &Local, key: &StreamKey) -> Point {
    (40u16..600)
        .step_by(4)
        .map(|y| Point::new(160.0, f32::from(y)))
        .find(|at| {
            hover_long(harness, app, local, *at).iter().any(|message| {
                matches!(message, Message::StreamHover(stream_hover::Message::Open { key: open, .. }) if open == key)
            })
        })
        .expect("ada's row opens her hover card")
}

/// A left click at `at` on the main screen of `app`.
fn click(harness: &mut Harness, app: &App, local: &Local, at: Point) -> Vec<Message> {
    let model = main::model(app);
    let mut frame = harness.frame(main::view(&model, &main::RailModel::solo(app), local, app));
    harness.click(&mut frame, at, mouse::Button::Left)
}

/// Draws the main screen of `app` with the cursor at `cursor`.
fn draw(harness: &mut Harness, app: &App, local: &Local, cursor: Point, name: &str) -> Vec<u8> {
    let model = main::model(app);
    let frame = harness.frame(main::view(&model, &main::RailModel::solo(app), local, app));
    harness.draw(&frame, cursor, name)
}

/// Every message of `messages` through `main::update`, and what the store is told.
fn update_all(local: &mut Local, app: &mut App, messages: Vec<Message>) -> Vec<UserAction> {
    let mut actions = Vec::new();
    for message in messages {
        for action in main::update(local, message, app) {
            app.apply(CoreEvent::User(action.clone()));
            // Resting on a participant asks for their profile ahead (#218).
            if !matches!(action, UserAction::HoverProfile { .. }) {
                actions.push(action);
            }
        }
    }
    actions
}

fn is_live_red(rgba: [u8; 4]) -> bool {
    let [r, g, b, _] = rgba;
    (i16::from(r) - 220).abs() <= 2
        && (i16::from(g) - 38).abs() <= 2
        && (i16::from(b) - 38).abs() <= 2
}

#[test]
fn live_badge_last_in_state_icons() {
    let mut app = app();
    let mut state = voice_state(ADA, ADA_CONNECTION);
    state["self_mute"] = true.into();
    state["self_deaf"] = true.into();
    state["self_video"] = true.into();
    state["self_stream"] = true.into();
    voice_update(&mut app, state);
    voice_update(&mut app, voice_state(BOB, "quiet-otter"));
    let local = Local::default();

    // The original's `VoiceStateIcons.tsx:91`: the badge comes after every icon.
    let ada = ada(&app, &local);
    assert_eq!(
        ada.icons.shown(),
        [
            StateIcon::Camera,
            StateIcon::Microphone(Tone::Muted),
            StateIcon::Speaker(Tone::Muted),
            StateIcon::Live,
        ]
    );
    // The row knows the share it stands for; bob's does not stream.
    assert_eq!(ada.stream, stream_of(&app, ADA_ID, ADA_CONNECTION));
    assert!(ada.stream.is_some());
    assert!(
        participants(&app, &local)
            .iter()
            .filter(|participant| participant.user_id != ADA_ID)
            .all(|participant| participant.stream.is_none())
    );

    // `LiveBadge.{tsx,module.css}`.
    assert_eq!(live_badge::LABEL, "LIVE");
    assert_eq!(live_badge::TOOLTIP, "Screen sharing");
    assert_eq!(live_badge::COLOR, iced::Color::from_rgb8(220, 38, 38));

    // Drawn at the end of ada's row: red pixels right of everything else in the row.
    let mut harness = Harness::new();
    let pixels = draw(&mut harness, &app, &local, AWAY, "stream_sidebar_live");
    let red: Vec<(usize, usize)> = (0..600)
        .flat_map(|y| (72..400).map(move |x| (x, y)))
        .filter(|&(x, y)| is_live_red(pixel(&pixels, x, y)))
        .collect();
    assert!(!red.is_empty(), "the LIVE badge is drawn");
    let leftmost = red.iter().map(|(x, _)| *x).min().expect("red pixels");
    assert!(
        leftmost > 300,
        "the badge sits at the end of the row, not at x = {leftmost}"
    );

    // The two tones: the pill of the sidebar (10 px text + 2 px padding) and the voice
    // tile's (1.25 rem high, with the HUD's 1 px border).
    let mut rows = |tone: LiveBadgeTone, name: &str| {
        let frame = harness.frame(container(live_badge::live_badge::<()>(tone)).padding(10));
        let pixels = harness.draw(&frame, AWAY, name);
        (0..SIZE.height as usize)
            .filter(|&y| (0..200).any(|x| is_live_red(pixel(&pixels, x, y))))
            .count()
    };
    let pill = rows(LiveBadgeTone::Default, "live_badge_default");
    let tile = rows(LiveBadgeTone::VoiceTile, "live_badge_voice_tile");
    assert!(
        (13..=14).contains(&pill),
        "the sidebar pill is 14 px high, saw {pill}"
    );
    assert!(
        (17..=20).contains(&tile),
        "the tile badge is 20 px high, saw {tile}"
    );
}

#[test]
fn guild_badge_when_someone_streams() {
    let mut app = app();
    let badge = |app: &App| {
        main::model(app)
            .guilds
            .iter()
            .find(|guild| guild.id == GUILD)
            .expect("Forked is in the rail")
            .voice
    };
    let green = Theme::DARK.colors().status_online.into_rgba8();
    let badge_pixels = |app: &App, name: &str| {
        let mut harness = Harness::new();
        let pixels = draw(&mut harness, app, &Local::default(), AWAY, name);
        (0..600)
            .flat_map(|y| (0..72).map(move |x| (x, y)))
            .filter(|&(x, y)| {
                let p = pixel(&pixels, x, y);
                (0..3).all(|c| (i16::from(p[c]) - i16::from(green[c])).abs() <= 3)
            })
            .count()
    };
    // Nobody in voice: no badge.
    assert_eq!(badge(&app), None);
    assert_eq!(badge_pixels(&app, "guild_rail_no_voice"), 0);

    // Somebody in voice, nobody streaming: the speaker badge (#1579).
    voice_update(&mut app, voice_state(ADA, ADA_CONNECTION));
    assert_eq!(badge(&app), Some(VoiceBadge::Voice));
    let green_pixels = badge_pixels(&app, "guild_rail_voice");
    assert!(
        green_pixels > 100,
        "a 1.25 rem green disc is drawn, saw {green_pixels} pixels"
    );

    // `VoiceBadge.tsx` with `activity = 'screenshare'`: the green disc on the icon's upper
    // right corner.
    let mut ada = voice_state(ADA, ADA_CONNECTION);
    ada["self_stream"] = true.into();
    voice_update(&mut app, ada);
    assert_eq!(badge(&app), Some(VoiceBadge::ScreenShare));
    let green_pixels = badge_pixels(&app, "guild_rail_stream");
    assert!(
        green_pixels > 100,
        "a 1.25 rem green disc is drawn, saw {green_pixels} pixels"
    );

    // The share ends: back to the speaker.
    let mut ada = voice_state(ADA, ADA_CONNECTION);
    ada["self_stream"] = false.into();
    voice_update(&mut app, ada);
    assert_eq!(badge(&app), Some(VoiceBadge::Voice));
}

#[test]
fn hover_card_shows_preview_or_placeholder() {
    let (mut app, key) = streaming_app();
    let preview = VideoKey::Preview {
        stream_key: key.to_string(),
    };

    // Nothing fetched and no frame bus: the placeholder, and "Watch stream".
    let card: CardModel = stream_hover::card_model(&app, &key, None);
    assert_eq!(card.preview, None);
    assert_eq!(card.label, "Watch stream");
    assert!(card.watch_enabled);
    assert!(card.protip);
    assert_eq!(stream_hover::NO_PREVIEW_YET, "No preview yet");
    assert_eq!(
        stream_hover::PROTIP,
        "Double-click someone to watch their stream."
    );

    // Fetched: the image on the bus.
    let bus = FrameBus::new();
    bus.publish(preview.clone(), TestPattern::new(320, 180).frame(1));
    assert_eq!(
        stream_hover::card_model(&app, &key, Some(&bus)).preview,
        None,
        "no answer yet: the frame is not this stream's preview"
    );
    user(&mut app, UserAction::RequestStreamPreview(key.clone()));
    app.apply(CoreEvent::Api(ApiResult::StreamPreview {
        key: key.clone(),
        found: true,
    }));
    assert_eq!(
        stream_hover::card_model(&app, &key, Some(&bus)).preview,
        Some(preview.clone())
    );
    // The server has none any more: the placeholder again, not the old image.
    user(&mut app, UserAction::RequestStreamPreview(key.clone()));
    app.apply(CoreEvent::Api(ApiResult::StreamPreview {
        key: key.clone(),
        found: false,
    }));
    assert_eq!(
        stream_hover::card_model(&app, &key, Some(&bus)).preview,
        None
    );

    // In the window: hovering ada's row opens the card after the delay and asks for the
    // preview; the card's button watches.
    let mut harness = Harness::new();
    let mut local = Local::default();
    local.stream_hover.frames = Some(bus);
    let at = ada_row(&mut harness, &app, &local, &key);
    let opened = hover_long(&mut harness, &app, &local, at);
    let actions = update_all(&mut local, &mut app, opened);
    assert!(
        actions.iter().any(
            |action| matches!(action, UserAction::RequestStreamPreview(asked) if *asked == key)
        ),
        "opening the card asks for the preview: {actions:?}"
    );
    assert_eq!(local.stream_hover.open_key(), Some(&key));

    // A cursor that only passes by does not open it.
    let mut passing = Local::default();
    let brief = event_at(
        &mut harness,
        &app,
        &passing,
        at,
        &[Event::Mouse(mouse::Event::CursorMoved { position: at })],
    );
    assert!(update_all(&mut passing, &mut app, brief).is_empty());
    assert_eq!(passing.stream_hover.open_key(), None);

    // The card is drawn right of the sidebar, beside the row; its button watches.
    draw(&mut harness, &app, &local, at, "stream_hover_card");
    let watch = (400u16..700)
        .step_by(6)
        .flat_map(|x| (0u16..600).step_by(6).map(move |y| (x, y)))
        .map(|(x, y)| Point::new(f32::from(x), f32::from(y)))
        .find_map(|point| {
            click(&mut harness, &app, &local, point)
                .into_iter()
                .find(|message| {
                    matches!(
                        message,
                        Message::StreamHover(stream_hover::Message::Watch(_))
                    )
                })
        })
        .expect("the card has a watch button");
    let actions = update_all(&mut local, &mut app, vec![watch]);
    assert!(
        actions
            .iter()
            .any(|action| matches!(action, UserAction::WatchStream(watched) if *watched == key)),
        "{actions:?}"
    );
    assert_eq!(
        local.stream_hover.open_key(),
        None,
        "watching closes the card"
    );

    // Watching: "Watching stream", nothing to press, no protip.
    let card = stream_hover::card_model(&app, &key, None);
    assert_eq!(card.label, "Watching stream");
    assert!(!card.watch_enabled);
    assert!(!card.protip);

    // Leaving the row and the card closes it; the card itself keeps it open.
    let mut local = Local::default();
    let opened = hover_long(&mut harness, &app, &local, at);
    update_all(&mut local, &mut app, opened);
    assert!(local.stream_hover.open_key().is_some());
    update_all(
        &mut local,
        &mut app,
        vec![
            Message::StreamHover(stream_hover::Message::CardEntered),
            Message::StreamHover(stream_hover::Message::RowAway(key.clone())),
        ],
    );
    assert!(
        local.stream_hover.open_key().is_some(),
        "the cursor is on the card"
    );
    update_all(
        &mut local,
        &mut app,
        vec![Message::StreamHover(stream_hover::Message::CardAway(
            key.clone(),
        ))],
    );
    assert_eq!(local.stream_hover.open_key(), None);
}

#[test]
fn own_stream_card_says_youre_streaming() {
    let mut app = app();
    let me = app.session.user().map(|user| user.id).expect("logged in");
    // The own share as another client of the same user sees it: not this connection's, so
    // it is watchable; this connection's own is not (checked through the model's `own`).
    let mut state = voice_state(me.0, "plain-heron");
    state["self_stream"] = true.into();
    voice_update(&mut app, state);
    let key = stream_of(&app, me, "plain-heron").expect("a key");
    let card = stream_hover::card_model(&app, &key, None);
    assert!(!card.own, "another device's share is not this connection's");
    assert_eq!(card.label, "Watch stream");
    assert_eq!(stream_hover::YOURE_STREAMING, "You're streaming!");
}

#[test]
fn double_click_watches() {
    let (mut app, key) = streaming_app();
    let mut harness = Harness::new();
    let mut local = Local::default();
    let at = ada_row(&mut harness, &app, &local, &key);

    // The first click opens ada's profile, as on any participant.
    let first = click(&mut harness, &app, &local, at);
    assert!(
        first.iter().any(
            |message| matches!(message, Message::OpenProfile { user_id, .. } if *user_id == ADA_ID)
        ),
        "{first:?}"
    );
    let actions = update_all(&mut local, &mut app, first);
    assert!(
        !actions
            .iter()
            .any(|action| matches!(action, UserAction::WatchStream(_))),
        "one click does not watch"
    );
    assert!(app.profiles.open.is_some());

    // The second, within 300 ms, lands on the profile's backdrop: it closes the profile and
    // watches ada's stream.
    let second = click(&mut harness, &app, &local, at);
    let actions = update_all(&mut local, &mut app, second);
    assert!(
        actions
            .iter()
            .any(|action| matches!(action, UserAction::WatchStream(watched) if *watched == key)),
        "{actions:?}"
    );
    assert!(app.profiles.open.is_none(), "the profile closes");
    assert!(app.voice.streams.is_watching(&key));
    assert_eq!(
        app.ui.selected_channel,
        Some(HANGOUT),
        "the double click also opens the stream's channel (#613)"
    );

    // Bob does not stream: a double click on his row only opens and closes his profile.
    let mut local = Local::default();
    let bob = (40u16..600)
        .step_by(4)
        .map(|y| Point::new(160.0, f32::from(y)))
        .find(|point| {
            click(&mut harness, &app, &local, *point)
                .iter()
                .any(|message| matches!(message, Message::OpenProfile { user_id, .. } if *user_id == Snowflake(BOB)))
        })
        .expect("bob's row");
    let mut watched = Vec::new();
    for _ in 0..2 {
        let clicked = click(&mut harness, &app, &local, bob);
        watched.extend(update_all(&mut local, &mut app, clicked));
    }
    assert!(
        !watched
            .iter()
            .any(|action| matches!(action, UserAction::WatchStream(_))),
        "{watched:?}"
    );
}

/// "Watch stream" on the hover card watches the stream and opens its channel's call view
/// with the stream focused (#613), as the original's `openAndWatchStream` /
/// `applyStreamWatchFocus` do: whether this client is elsewhere or already in the call
/// while another channel is open.
#[test]
fn hover_card_watch_opens_the_call_view_on_the_stream() {
    for already_in_call in [false, true] {
        let (mut app, key) = streaming_app();
        if already_in_call {
            user(
                &mut app,
                UserAction::JoinVoice {
                    guild_id: Some(GUILD),
                    channel_id: HANGOUT,
                },
            );
            voice_update(&mut app, voice_state(common::CHARLIE, "calm-heron"));
            user(&mut app, UserAction::SelectChannel(common::GENERAL));
        }
        assert_eq!(app.ui.selected_channel, Some(common::GENERAL));
        let mut harness = Harness::new();
        let mut local = Local::default();
        local.call.sync(&app);
        let at = ada_row(&mut harness, &app, &local, &key);
        let opened = hover_long(&mut harness, &app, &local, at);
        update_all(&mut local, &mut app, opened);
        let watch = (400u16..700)
            .step_by(6)
            .flat_map(|x| (0u16..600).step_by(6).map(move |y| (x, y)))
            .map(|(x, y)| Point::new(f32::from(x), f32::from(y)))
            .find_map(|point| {
                click(&mut harness, &app, &local, point)
                    .into_iter()
                    .find(|message| {
                        matches!(
                            message,
                            Message::StreamHover(stream_hover::Message::Watch(_))
                        )
                    })
            })
            .expect("the card has a watch button");
        update_all(&mut local, &mut app, vec![watch]);
        // What the app does with every new snapshot.
        local.call.sync(&app);

        assert!(
            app.voice.streams.is_watching(&key),
            "in call: {already_in_call}"
        );
        assert_eq!(
            app.ui.selected_channel,
            Some(HANGOUT),
            "the view moves to the stream's channel (in call: {already_in_call})"
        );
        let Some(CallViewModel::Call(call)) = call::model(&app) else {
            panic!("the call view of #Hangout (in call: {already_in_call})");
        };
        let focused = focus::focused(&call, &local.call).expect("a focused stream");
        assert_eq!(focused.key, key, "in call: {already_in_call}");
    }
}
