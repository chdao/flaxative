//! The stream tiles of the call view (Screen share plan, Task 23; spec §10 "Stream tile"):
//! one tile per screen share next to its sharer's avatar tile, with "Watch stream" and "Add
//! stream" while not watching, the video while watching, the ended, buffering and failed
//! overlays, the own tile's hidden and paused states, the info pill with the LIVE badge,
//! and the control pill with the stream volume and the spectators.
//!
//! The store is driven through `App::apply` with the fixtures; the widgets run through
//! iced's widget protocol with the software renderer.

use flaxative_core::voice::stream::BUFFERING_AFTER;
use flaxative_core::voice::{
    CaptureCapabilities, CaptureEvent, CaptureSourceInfo, CaptureSources, SourceChoice, SourceKind,
    TrackSource, VoiceEvent,
};
use flaxative_core::{App, CoreEvent, Effect, UserAction};
use flaxative_ui::screens::main::call::stream_tile::{self, Overlay, StreamTileModel};
use flaxative_ui::screens::main::call::{self, CallViewModel, grid};
use flaxative_video::{FrameBus, VideoKey};
use fluxer_proto::stream::StreamKey;
use fluxer_proto::{GatewayEvent, Snowflake};
use iced::widget::container;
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
/// Where the cursor rests while a frame is drawn: on nothing.
const AWAY: Point = Point::new(899.0, 599.0);

fn identity(user: u64, connection: &str) -> String {
    format!("user_{user}_{connection}")
}

fn screen_sid(connection: &str) -> String {
    format!("TR_{connection}_screen")
}

fn key(connection: &str) -> StreamKey {
    StreamKey::new(Some(GUILD), Some(HANGOUT), connection)
}

fn room(app: &mut App, event: VoiceEvent) -> Vec<Effect> {
    app.apply(CoreEvent::Voice(event))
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

/// `user` enters #Hangout as `connection`, sharing a screen; with `audio` its sound too.
fn streamer(app: &mut App, user: u64, connection: &str, audio: bool) {
    let mut state = voice_state(user, connection);
    state["self_stream"] = true.into();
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
            sid: screen_sid(connection),
            source: TrackSource::ScreenShare,
        },
    );
    if audio {
        room(
            app,
            VoiceEvent::TrackPublished {
                identity: identity(user, connection),
                sid: format!("TR_{connection}_screen_audio"),
                source: TrackSource::ScreenShareAudio,
            },
        );
    }
}

fn streams(app: &App) -> Vec<StreamTileModel> {
    match call::model(app) {
        Some(CallViewModel::Call(model)) => model.streams,
        other => panic!("expected the call view, got {other:?}"),
    }
}

fn stream_of(app: &App, connection: &str) -> StreamTileModel {
    streams(app)
        .into_iter()
        .find(|tile| tile.key.connection_id == connection)
        .unwrap_or_else(|| panic!("no stream tile of {connection}"))
}

/// Every message the tile publishes when clicked anywhere, each once, in order.
fn click_everywhere(
    tile: &StreamTileModel,
    bus: &FrameBus,
    width: f32,
    height: f32,
) -> Vec<call::Message> {
    let mut harness = Harness::new();
    let mut hits = Vec::new();
    #[expect(
        clippy::cast_possible_truncation,
        clippy::cast_sign_loss,
        reason = "small positive sizes"
    )]
    let (w, h) = (width as u16, height as u16);
    for y in (0..h).step_by(3) {
        for x in (0..w).step_by(3) {
            let mut frame = harness.frame(stream_tile::view(tile, bus, width, height));
            let at = Point::new(f32::from(x), f32::from(y));
            for message in harness.click(&mut frame, at, mouse::Button::Left) {
                if !hits.contains(&message) {
                    hits.push(message);
                }
            }
        }
    }
    hits
}

/// The index of ada's avatar tile.
fn entries_ada(model: &call::CallModel) -> usize {
    model
        .tiles
        .iter()
        .position(|tile| tile.connection_id == ADAS)
        .expect("ada's tile")
}

#[test]
fn overlay_buttons_collapse_at_300_and_190() {
    // Wide: both buttons with their labels, 2 rem high.
    let wide = stream_tile::buttons(400.0);
    assert!(wide.primary_label && wide.secondary_label, "{wide:?}");
    assert!((wide.height - 32.0).abs() < f32::EPSILON);
    // At 300 px the secondary ("Add stream") loses its label.
    let at_300 = stream_tile::buttons(300.0);
    assert!(
        at_300.primary_label && !at_300.secondary_label,
        "{at_300:?}"
    );
    assert!(stream_tile::buttons(301.0).secondary_label);
    // At 230 px both get smaller: 1.875 rem high, 12 px text.
    let at_230 = stream_tile::buttons(230.0);
    assert!((at_230.height - 30.0).abs() < f32::EPSILON, "{at_230:?}");
    assert!((at_230.text_size - 12.0).abs() < f32::EPSILON);
    assert!((stream_tile::buttons(231.0).height - 32.0).abs() < f32::EPSILON);
    // At 190 px "Watch stream" loses its label too.
    let at_190 = stream_tile::buttons(190.0);
    assert!(
        !at_190.primary_label && !at_190.secondary_label,
        "{at_190:?}"
    );
    assert!(stream_tile::buttons(191.0).primary_label);

    // Drawn at 180 px wide, both buttons are still there, as icons.
    let mut app = in_call();
    streamer(&mut app, ADA, ADAS, false);
    streamer(&mut app, BOB, BOBS, false);
    user(&mut app, UserAction::WatchStream(key(BOBS)));
    let ada = stream_of(&app, ADAS);
    let hits = click_everywhere(&ada, &FrameBus::new(), 180.0, 101.25);
    assert!(
        hits.contains(&call::Message::WatchStream(key(ADAS))),
        "{hits:?}"
    );
    assert!(
        hits.contains(&call::Message::AddStream(key(ADAS))),
        "{hits:?}"
    );
}

#[test]
fn watch_emits_watch_stream() {
    let mut app = in_call();
    streamer(&mut app, ADA, ADAS, false);

    // A tile of its own next to ada's avatar tile, in the grid.
    let Some(CallViewModel::Call(model)) = call::model(&app) else {
        panic!("expected the call view");
    };
    assert_eq!(model.streams.len(), 1, "{:?}", model.streams);
    let entries = grid::arrange(&model);
    let order: Vec<String> = entries
        .iter()
        .map(|entry| match entry {
            grid::Entry::Participant(index) => model.tiles[*index].connection_id.clone(),
            grid::Entry::Stream(index) => {
                format!("stream {}", model.streams[*index].key.connection_id)
            }
        })
        .collect();
    let ada_at = order.iter().position(|id| id == ADAS).expect("ada's tile");
    assert_eq!(order[ada_at + 1], format!("stream {ADAS}"), "{order:?}");
    // Stream tiles count in the grid's sizing: two people and one stream are three tiles.
    let metrics = grid::metrics(entries.len(), Size::new(1280.0, 720.0), false);
    assert_eq!(metrics.visible, 3);

    // Not watching anything yet: "Watch stream" only, no "Add stream".
    let tile = &model.streams[0];
    assert_eq!(tile.overlay, Overlay::Watch { can_add: false });
    assert_eq!(tile.name, model.tiles[entries_ada(&model)].name);
    let hits = click_everywhere(tile, &FrameBus::new(), 320.0, 180.0);
    assert_eq!(hits, [call::Message::WatchStream(key(ADAS))]);
    let action = call::Message::WatchStream(key(ADAS)).into_action();
    assert_eq!(
        format!("{action:?}"),
        format!("{:?}", Some(UserAction::WatchStream(key(ADAS))))
    );
    let add = call::Message::AddStream(key(ADAS)).into_action();
    assert_eq!(
        format!("{add:?}"),
        format!("{:?}", Some(UserAction::AddStream(key(ADAS))))
    );

    // Watching another stream: "Add stream" keeps it and adds this one.
    streamer(&mut app, BOB, BOBS, false);
    user(&mut app, UserAction::WatchStream(key(BOBS)));
    let tile = stream_of(&app, ADAS);
    assert_eq!(tile.overlay, Overlay::Watch { can_add: true });
    let hits = click_everywhere(&tile, &FrameBus::new(), 320.0, 180.0);
    assert_eq!(
        hits,
        [
            call::Message::WatchStream(key(ADAS)),
            call::Message::AddStream(key(ADAS))
        ]
    );
}

#[test]
fn states_render_their_overlays() {
    let mut app = in_call();
    streamer(&mut app, ADA, ADAS, false);
    let bus = FrameBus::new();
    let mut harness = Harness::new();
    let mut draw = |tile: &StreamTileModel, name: &str| {
        let frame =
            harness.frame(container(stream_tile::view(tile, &bus, 320.0, 180.0)).padding(40));
        harness.draw(&frame, AWAY, name)
    };

    // Not watching, no preview yet: the surface, dimmed under the prompt.
    let tile = stream_of(&app, ADAS);
    assert_eq!(tile.video, None);
    assert_eq!(tile.info, None);
    draw(&tile, "stream_not_watching");
    // Once the server has a preview, it is drawn under the prompt.
    app.apply(CoreEvent::Api(flaxative_core::ApiResult::StreamPreview {
        key: key(ADAS),
        found: true,
    }));
    assert_eq!(
        stream_of(&app, ADAS).video,
        Some(VideoKey::Preview {
            stream_key: key(ADAS).to_string()
        })
    );

    // Watching: the room's video of the share, nothing over it while it waits for frames.
    let effects = app.apply(CoreEvent::User(UserAction::WatchStream(key(ADAS))));
    let buffering = effects
        .iter()
        .find_map(|effect| match effect {
            Effect::Schedule { id, after } if *after == BUFFERING_AFTER => Some(*id),
            _ => None,
        })
        .expect("the buffering timer");
    let tile = stream_of(&app, ADAS);
    assert_eq!(tile.overlay, Overlay::None);
    assert_eq!(
        tile.video,
        Some(VideoKey::Remote {
            sid: screen_sid(ADAS)
        })
    );

    // No frame for 5 s: "Stream buffering".
    app.apply(CoreEvent::Timer(buffering));
    assert_eq!(stream_of(&app, ADAS).overlay, Overlay::Buffering);
    draw(&stream_of(&app, ADAS), "stream_buffering");

    // Frames: the video with its size in the info pill.
    room(
        &mut app,
        VoiceEvent::VideoFrameInfo {
            identity: identity(ADA, ADAS),
            sid: screen_sid(ADAS),
            width: 1920,
            height: 1080,
        },
    );
    let playing = stream_of(&app, ADAS);
    assert_eq!(playing.overlay, Overlay::None);
    assert_eq!(playing.info.as_deref(), Some("1080p"));
    let video = draw(&playing, "stream_watching");

    // The share went: "Stream ended" with "Stop watching", which stops watching.
    room(
        &mut app,
        VoiceEvent::TrackUnpublished {
            identity: identity(ADA, ADAS),
            sid: screen_sid(ADAS),
        },
    );
    let ended = stream_of(&app, ADAS);
    assert_eq!(ended.overlay, Overlay::Ended);
    assert_eq!(ended.info, None, "no info pill over an ended stream");
    let dark = draw(&ended, "stream_ended");
    // The strong overlay darkens the tile.
    let at = |pixels: &[u8]| headless::pixel(pixels, 60, 60);
    assert!(
        at(&dark)[0] <= at(&video)[0],
        "{:?} vs {:?}",
        at(&dark),
        at(&video)
    );
    let hits = click_everywhere(&ended, &bus, 320.0, 180.0);
    assert_eq!(hits, [call::Message::StopWatching(key(ADAS))]);
    // Once ada's voice state no longer shares, the stream is no longer watched and its
    // tile goes (#867).
    voice_update(&mut app, voice_state(ADA, ADAS));
    assert!(!app.voice.streams.is_watching(&key(ADAS)));
    assert!(streams(&app).is_empty(), "{:?}", streams(&app));
    assert_eq!(stream_tile::STREAM_ENDED, "Stream ended");
    assert_eq!(stream_tile::STOP_WATCHING, "Stop watching");

    // The room could not receive it: "Watching failed :(" with the code.
    let mut failed = in_call();
    streamer(&mut failed, ADA, ADAS, false);
    user(&mut failed, UserAction::WatchStream(key(ADAS)));
    room(
        &mut failed,
        VoiceEvent::SubscriptionFailed {
            identity: identity(ADA, ADAS),
            sid: screen_sid(ADAS),
            error: "4003".to_owned(),
        },
    );
    let tile = stream_of(&failed, ADAS);
    assert_eq!(
        tile.overlay,
        Overlay::Failed {
            code: "4003".to_owned()
        }
    );
    assert_eq!(stream_tile::failed_subtext("4003"), "error code 4003");
    draw(&tile, "stream_failed");

    // The own stream: the local capture, then hidden, then paused while unfocused.
    let mut own = in_call();
    let mut state = voice_state(CHARLIE, MINE);
    state["self_stream"] = true.into();
    voice_update(&mut own, state);
    let tile = stream_of(&own, MINE);
    assert!(tile.own);
    assert_eq!(tile.overlay, Overlay::None);
    assert_eq!(tile.video, Some(VideoKey::LocalCapture));
    user(&mut own, UserAction::WindowFocus(false));
    assert_eq!(stream_of(&own, MINE).overlay, Overlay::OwnPaused);
    draw(&stream_of(&own, MINE), "stream_own_paused");
    user(
        &mut own,
        UserAction::SetVoiceSetting(
            flaxative_core::voice::VoiceSettingChange::ShowMyOwnScreenShare(false),
        ),
    );
    let hidden = stream_of(&own, MINE);
    assert_eq!(hidden.overlay, Overlay::OwnHidden);
    assert_eq!(hidden.video, None);
    draw(&hidden, "stream_own_hidden");
    // "Watch stream" on the hidden tile shows it again.
    let hits = click_everywhere(&hidden, &bus, 320.0, 180.0);
    assert_eq!(hits, [call::Message::ShowOwnStream]);
    let action = call::Message::ShowOwnStream.into_action();
    assert_eq!(
        format!("{action:?}"),
        format!(
            "{:?}",
            Some(UserAction::SetVoiceSetting(
                flaxative_core::voice::VoiceSettingChange::ShowMyOwnScreenShare(true)
            ))
        )
    );
    // The stalled capture has its own words.
    assert_eq!(
        stream_tile::NOT_UPDATING,
        "What you're sharing isn't updating"
    );
    let stalled = StreamTileModel {
        overlay: Overlay::OwnStalled,
        ..stream_of(&own, MINE)
    };
    draw(&stalled, "stream_own_stalled");
}

#[test]
fn viewer_count_excludes_owner() {
    let mut app = in_call();
    streamer(&mut app, ADA, ADAS, false);
    // bob watches ada's stream; ada's phone lists her own stream, which does not count.
    let mut bob = voice_state(BOB, BOBS);
    bob["viewer_stream_keys"] = vec![key(ADAS).to_string()].into();
    voice_update(&mut app, bob);
    let mut phone = voice_state(ADA, "calm-heron");
    phone["is_mobile"] = true.into();
    phone["viewer_stream_keys"] = vec![key(ADAS).to_string()].into();
    voice_update(&mut app, phone);

    let tile = stream_of(&app, ADAS);
    let viewers: Vec<Snowflake> = tile.spectators.iter().map(|s| s.user_id).collect();
    assert_eq!(viewers, [Snowflake(BOB)]);
    assert_eq!(
        call::spectators::watching(tile.spectators.len()),
        "1 watching"
    );
    assert_eq!(
        call::spectators::title(tile.spectators.len()),
        "Spectators - 1"
    );
    // With someone watching, the control pill shows even without the pointer on the tile.
    assert!(tile.control_pill());
    let mut harness = Harness::new();
    let bus = FrameBus::new();
    let frame = harness.frame(container(stream_tile::view(&tile, &bus, 320.0, 180.0)).padding(40));
    harness.draw(&frame, AWAY, "stream_viewers");

    // Nobody else watching: no pill.
    let mut alone = in_call();
    streamer(&mut alone, ADA, ADAS, false);
    let tile = stream_of(&alone, ADAS);
    assert!(tile.spectators.is_empty());
    assert!(!tile.control_pill());
}

#[test]
fn volume_slider_emits_set_stream_volume() {
    let mut app = in_call();
    streamer(&mut app, ADA, ADAS, true);
    // Not watching: no stream sound to set.
    assert_eq!(stream_of(&app, ADAS).audio, None);

    user(&mut app, UserAction::WatchStream(key(ADAS)));
    let tile = stream_of(&app, ADAS);
    let audio = tile.audio.expect("the stream's sound");
    assert_eq!((audio.volume, audio.muted), (100, false));
    assert!(tile.control_pill());

    let hits = click_everywhere(&tile, &FrameBus::new(), 320.0, 180.0);
    let volumes: Vec<u8> = hits
        .iter()
        .filter_map(|message| match message {
            call::Message::SetStreamVolume { key: k, percent } if *k == key(ADAS) => Some(*percent),
            _ => None,
        })
        .collect();
    assert!(!volumes.is_empty(), "{hits:?}");
    assert!(volumes.iter().all(|percent| *percent <= 200), "{volumes:?}");
    assert!(
        volumes.contains(&0) || volumes.iter().any(|p| *p < 100),
        "{volumes:?}"
    );
    assert!(volumes.iter().any(|p| *p > 100), "{volumes:?}");
    // The speaker mutes the stream.
    assert!(
        hits.contains(&call::Message::SetStreamMuted {
            key: key(ADAS),
            muted: true
        }),
        "{hits:?}"
    );
    let action = call::Message::SetStreamVolume {
        key: key(ADAS),
        percent: 150,
    }
    .into_action();
    assert_eq!(
        format!("{action:?}"),
        format!(
            "{:?}",
            Some(UserAction::SetStreamVolume {
                key: key(ADAS),
                percent: 150
            })
        )
    );

    // What the store keeps is what the pill shows.
    user(
        &mut app,
        UserAction::SetStreamMuted {
            key: key(ADAS),
            muted: true,
        },
    );
    user(
        &mut app,
        UserAction::SetStreamVolume {
            key: key(ADAS),
            percent: 150,
        },
    );
    let audio = stream_of(&app, ADAS).audio.expect("the stream's sound");
    assert_eq!((audio.volume, audio.muted), (150, true));
}

/// Stream details (#1166): a watched stream's tile has the info mark, shown on hover; a click
/// on it opens the stream details of its video, and the mark stays while they are open. A
/// stream not watched has none.
#[test]
fn a_watched_stream_has_the_info_mark() {
    use flaxative_core::voice::details::DetailsTarget;
    use flaxative_ui::screens::main::call::stream_details;

    let mut app = in_call();
    streamer(&mut app, ADA, ADAS, false);
    assert_eq!(stream_of(&app, ADAS).details, None, "not watched");
    user(&mut app, UserAction::WatchStream(key(ADAS)));
    room(
        &mut app,
        VoiceEvent::VideoFrameInfo {
            identity: identity(ADA, ADAS),
            sid: screen_sid(ADAS),
            width: 1920,
            height: 1080,
        },
    );
    let target = DetailsTarget::Remote {
        sid: screen_sid(ADAS),
    };
    let tile = stream_of(&app, ADAS);
    assert_eq!(tile.details.as_ref(), Some(&target));
    assert!(!tile.details_open);

    // The mark sits left of the HUD, at the top right: a click there names the video.
    let bus = FrameBus::new();
    let mut harness = Harness::new();
    let mut toggles = Vec::new();
    for y in (6_u16..26).step_by(4) {
        for x in (150_u16..320).step_by(4) {
            let mut frame = harness.frame(stream_tile::view(&tile, &bus, 320.0, 180.0));
            let at = Point::new(f32::from(x), f32::from(y));
            for message in harness.click(&mut frame, at, mouse::Button::Left) {
                if let call::Message::Details(stream_details::Message::Toggle { target, .. }) =
                    message
                {
                    toggles.push(target);
                }
            }
        }
    }
    assert!(!toggles.is_empty(), "the mark answers a click");
    assert!(toggles.iter().all(|toggled| *toggled == target));
    // The pointer away from the tile: no mark to click.
    let mut frame = harness.frame(stream_tile::view(&tile, &bus, 320.0, 180.0));
    assert!(
        harness
            .click(&mut frame, AWAY, mouse::Button::Left)
            .is_empty()
    );

    // Through the screen's state: the store opens the panel and reads at once.
    let mut state = stream_details::State::default();
    let actions = stream_details::update(
        &mut state,
        stream_details::Message::Toggle {
            target: target.clone(),
            anchor: iced::Rectangle::new(Point::new(10.0, 10.0), Size::new(20.0, 20.0)),
        },
        &app,
    );
    assert_eq!(
        format!("{actions:?}"),
        format!("{:?}", [UserAction::OpenStreamDetails(target.clone())])
    );
    let effects = app.apply(CoreEvent::User(actions[0].clone()));
    assert!(effects.iter().any(|effect| matches!(
        effect,
        Effect::Voice(flaxative_core::voice::VoiceCommand::ReadStreamStats(read)) if read == &target
    )));
    assert!(state.anchor().is_some());
    assert!(stream_of(&app, ADAS).details_open, "the mark stays shown");
    let model = flaxative_core::voice::details::stream_details(&app).expect("open");
    assert_eq!(model.target, target);
    assert_eq!(
        stream_details::copy_text(&app).as_deref(),
        Some("Stream details\n")
    );

    // A click beside the panel closes it.
    let actions = stream_details::update(&mut state, stream_details::Message::Close, &app);
    user(&mut app, actions[0].clone());
    assert!(!stream_of(&app, ADAS).details_open);
    assert!(state.anchor().is_none());
    assert_eq!(stream_details::copy_text(&app), None);
}

/// The capture's `Stalled` turns the own tile to "What you're sharing isn't updating" until
/// `Resumed`; the paused preview of an unfocused window comes first, as in the original
/// (#246).
#[test]
fn own_capture_stall_shows_not_updating() {
    let mut own = in_call();
    let capture = |app: &mut App, event| app.apply(CoreEvent::Capture(event));
    capture(
        &mut own,
        CaptureEvent::Sources(CaptureSources {
            sources: vec![CaptureSourceInfo {
                id: "screen-1".to_owned(),
                kind: SourceKind::Screen,
                title: "Screen 1".to_owned(),
                app_name: None,
                pid: None,
                hints: Default::default(),
            }],
            capabilities: CaptureCapabilities {
                in_app_picker: true,
                window_audio: true,
            },
        }),
    );
    user(
        &mut own,
        UserAction::OpenScreenSharePicker { switch: false },
    );
    user(
        &mut own,
        UserAction::StartScreenShare(SourceChoice::Source("screen-1".to_owned())),
    );
    capture(
        &mut own,
        CaptureEvent::Started {
            width: 1920,
            height: 1080,
        },
    );
    let mut state = voice_state(CHARLIE, MINE);
    state["self_stream"] = true.into();
    voice_update(&mut own, state);
    assert_eq!(stream_of(&own, MINE).overlay, Overlay::None);
    capture(&mut own, CaptureEvent::Stalled);
    let stalled = stream_of(&own, MINE);
    assert_eq!(stalled.overlay, Overlay::OwnStalled);
    assert_eq!(stalled.video, Some(VideoKey::LocalCapture));
    user(&mut own, UserAction::WindowFocus(false));
    assert_eq!(stream_of(&own, MINE).overlay, Overlay::OwnPaused);
    user(&mut own, UserAction::WindowFocus(true));
    capture(&mut own, CaptureEvent::Resumed);
    assert_eq!(stream_of(&own, MINE).overlay, Overlay::None);
}
