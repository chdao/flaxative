//! Video players (Text chat plan, Task 66; spec §19): which players exist, their commands,
//! the GIFV rules, the lightbox hand-off, the hidden-window hold and the saved media volume.

use std::time::Duration;

use flaxative_core::chat::video::{
    MAX_GIFV_PLAYERS, MAX_VIDEO_PLAYERS, MediaCommand, MediaEvent, MediaVolume, PlayerId,
    VOLUME_SAVE_DELAY, VideoError, VideoKind, VideoState, VideoTarget, format_media_time,
};
use flaxative_core::selectors::{gifv_playing, video_player};
use flaxative_core::{
    ApiResult, App, Auth, CoreConfig, CoreEvent, Effect, PersistOp, PersistResult, UserAction,
};
use fluxer_proto::{
    GatewayEvent, LoginResponse, Message, ReadyPayload, Snowflake, UserSettings, WellKnown,
};
use secrecy::SecretString;
use serde_json::json;
use url::Url;
use uuid::Uuid;

const WELL_KNOWN: &str = include_str!("../../../fixtures/rest/well_known.json");
const LOGIN_OK: &str = include_str!("../../../fixtures/rest/login_ok.json");
const READY: &str = include_str!("../../../fixtures/gateway/ready.json");

const ADA: u64 = 1_554_240_000_000_000_002;
/// Guild text channel of the `READY` fixture.
const TEXT: Snowflake = Snowflake(1_554_245_923_565_993_984);
/// Another text channel of the `READY` fixture.
const OTHER: Snowflake = Snowflake(1_554_245_927_860_961_281);

/// Messages with videos: `VIDEOS` has three video attachments and a picture.
const VIDEOS: Snowflake = Snowflake(1_554_250_000_000_000_010);
const V1: Snowflake = Snowflake(1_554_250_000_000_000_111);
const V2: Snowflake = Snowflake(1_554_250_000_000_000_112);
const V3: Snowflake = Snowflake(1_554_250_000_000_000_113);
const PICTURE: Snowflake = Snowflake(1_554_250_000_000_000_114);
/// `MORE` has two more video attachments and a video embed.
const MORE: Snowflake = Snowflake(1_554_250_000_000_000_020);
const V4: Snowflake = Snowflake(1_554_250_000_000_000_121);
const V5: Snowflake = Snowflake(1_554_250_000_000_000_122);
/// Six messages with one GIFV embed each.
const GIFS: [Snowflake; 6] = [
    Snowflake(1_554_250_000_000_000_031),
    Snowflake(1_554_250_000_000_000_032),
    Snowflake(1_554_250_000_000_000_033),
    Snowflake(1_554_250_000_000_000_034),
    Snowflake(1_554_250_000_000_000_035),
    Snowflake(1_554_250_000_000_000_036),
];

fn ready() -> ReadyPayload {
    let frame: serde_json::Value = serde_json::from_str(READY).expect("ready fixture");
    serde_json::from_value(frame["d"].clone()).expect("ready payload")
}

fn attachment(id: Snowflake, filename: &str, content_type: &str) -> serde_json::Value {
    json!({
        "id": id.to_string(),
        "filename": filename,
        "content_type": content_type,
        "size": 1000,
        "url": format!("https://cdn.example/attachments/{id}/{filename}"),
        "proxy_url": format!("https://media.example/attachments/{id}/{filename}?sig=1"),
    })
}

fn message(
    id: Snowflake,
    attachments: Vec<serde_json::Value>,
    embeds: Vec<serde_json::Value>,
) -> Message {
    serde_json::from_value(json!({
        "id": id.to_string(),
        "channel_id": TEXT.to_string(),
        "author": {"id": ADA.to_string(), "username": "ada", "discriminator": "0000"},
        "type": 0,
        "content": "",
        "timestamp": "2026-11-11T14:00:00.000Z",
        "attachments": attachments,
        "embeds": embeds,
    }))
    .expect("message")
}

fn gifv_embed(n: usize) -> serde_json::Value {
    json!({
        "type": "gifv",
        "url": format!("https://tenor.example/view/{n}"),
        "video": {
            "url": format!("https://tenor.example/{n}.mp4"),
            "proxy_url": format!("https://media.example/external/{n}.mp4"),
            "width": 498,
            "height": 280,
        },
        "thumbnail": {
            "url": format!("https://tenor.example/{n}.png"),
            "proxy_url": format!("https://media.example/external/{n}.png"),
            "width": 498,
            "height": 280,
        },
    })
}

fn messages() -> Vec<Message> {
    let mut items = vec![
        message(
            VIDEOS,
            vec![
                attachment(V1, "1.mp4", "video/mp4"),
                attachment(PICTURE, "p.png", "image/png"),
                attachment(V2, "2.webm", "video/webm"),
                attachment(V3, "3.mov", "video/quicktime"),
            ],
            vec![],
        ),
        message(
            MORE,
            vec![
                attachment(V4, "4.mp4", "video/mp4"),
                attachment(V5, "5.mp4", "video/mp4"),
            ],
            vec![json!({
                "type": "video",
                "url": "https://videos.example/watch/1",
                "video": {
                    "url": "https://videos.example/1.mp4",
                    "proxy_url": "https://media.example/external/v1.mp4",
                },
            })],
        ),
    ];
    for (n, id) in GIFS.iter().enumerate() {
        items.push(message(*id, vec![], vec![gifv_embed(n)]));
    }
    items.reverse();
    items
}

fn login() -> App {
    login_with(flaxative_core::LocalSettings::new(
        Uuid::nil(),
        "t".repeat(32),
    ))
}

fn login_with(settings: flaxative_core::LocalSettings) -> App {
    let mut app = App::new(CoreConfig::new(
        Url::parse("https://fluxer.forked.io").expect("instance URL"),
    ));
    app.apply(CoreEvent::Persisted(PersistResult::Loaded {
        token: None,
        settings,
        cached_ready: None,
    }));
    let well_known: WellKnown = serde_json::from_str(WELL_KNOWN).expect("well_known fixture");
    let login: LoginResponse = serde_json::from_str(LOGIN_OK).expect("login_ok fixture");
    app.apply(user(UserAction::SubmitLogin {
        login: "charles@example.com".to_owned(),
        password: SecretString::from("correct horse"),
    }));
    app.apply(CoreEvent::Api(ApiResult::Discover(well_known)));
    app.apply(CoreEvent::Api(ApiResult::Login(login)));
    assert!(matches!(app.session.auth, Auth::LoggedIn { .. }));
    app.apply(CoreEvent::Gateway(GatewayEvent::Ready(Box::new(ready()))));
    app
}

/// Logged in, `TEXT` open with the video messages loaded.
fn app() -> App {
    let mut app = login();
    app.apply(user(UserAction::SelectChannel(TEXT)));
    app.apply(CoreEvent::Api(ApiResult::Messages {
        channel_id: TEXT,
        before: None,
        items: messages(),
    }));
    app
}

fn user(action: UserAction) -> CoreEvent {
    CoreEvent::User(action)
}

fn media_event(event: MediaEvent) -> CoreEvent {
    CoreEvent::Media(event)
}

fn attachment_target(message_id: Snowflake, attachment_id: Snowflake) -> VideoTarget {
    VideoTarget::Attachment {
        message_id,
        attachment_id,
    }
}

fn gifv_target(n: usize) -> VideoTarget {
    VideoTarget::Embed {
        message_id: GIFS[n],
        embed_index: 0,
    }
}

fn commands(effects: &[Effect]) -> Vec<MediaCommand> {
    effects
        .iter()
        .filter_map(|effect| match effect {
            Effect::Media(command) => Some(command.clone()),
            _ => None,
        })
        .collect()
}

/// The ids of the players `effects` open.
fn opened(effects: &[Effect]) -> Vec<PlayerId> {
    commands(effects)
        .into_iter()
        .filter_map(|command| match command {
            MediaCommand::Open { id, .. } => Some(id),
            _ => None,
        })
        .collect()
}

fn closed(effects: &[Effect]) -> Vec<PlayerId> {
    commands(effects)
        .into_iter()
        .filter_map(|command| match command {
            MediaCommand::Close(id) => Some(id),
            _ => None,
        })
        .collect()
}

/// Plays `target` and reports it opened with a 60 s duration and sound; returns its id.
fn play_opened(app: &mut App, target: VideoTarget) -> PlayerId {
    let effects = app.apply(user(UserAction::PlayVideo(target)));
    let ids = opened(&effects);
    assert_eq!(ids.len(), 1, "{effects:?}");
    let id = ids[0];
    app.apply(media_event(MediaEvent::Opened {
        id,
        duration: Some(Duration::from_secs(60)),
        width: 1280,
        height: 720,
        has_audio: true,
    }));
    id
}

fn state(app: &App, target: &VideoTarget) -> VideoState {
    video_player(app, target).expect("a player").state
}

fn gifv_view(n: usize, visible: bool, hovered: bool) -> CoreEvent {
    user(UserAction::GifvView {
        target: gifv_target(n),
        url: format!("https://media.example/external/{n}.mp4"),
        visible,
        hovered,
    })
}

fn set_gif_auto_play(app: &mut App, on: bool) {
    app.apply(CoreEvent::Gateway(GatewayEvent::UserSettingsUpdate(
        UserSettings::from(json!({"gif_auto_play": on})),
    )));
}

#[test]
fn play_video_opens_a_player_with_the_proxy_url_and_saved_gain() {
    let mut app = app();
    app.apply(user(UserAction::SetMediaVolume(0.5)));
    let effects = app.apply(user(UserAction::PlayVideo(attachment_target(VIDEOS, V1))));
    let open = commands(&effects);
    let [
        MediaCommand::Open {
            url,
            kind,
            autoplay,
            looping,
            start,
            gain,
            ..
        },
    ] = open.as_slice()
    else {
        panic!("one open: {open:?}");
    };
    assert_eq!(
        url,
        &format!("https://media.example/attachments/{V1}/1.mp4?sig=1")
    );
    assert_eq!(*kind, VideoKind::Video);
    assert!(*autoplay);
    assert!(!*looping);
    assert_eq!(*start, Duration::ZERO);
    assert!((gain - 0.5_f32.powf(2.8)).abs() < 1e-6, "{gain}");
    assert_eq!(
        state(&app, &attachment_target(VIDEOS, V1)),
        VideoState::Loading
    );

    // A video embed plays its `video.proxy_url`.
    let effects = app.apply(user(UserAction::PlayVideo(VideoTarget::Embed {
        message_id: MORE,
        embed_index: 0,
    })));
    let open = commands(&effects);
    assert!(
        matches!(open.as_slice(), [MediaCommand::Open { url, kind: VideoKind::Video, .. }]
            if url == "https://media.example/external/v1.mp4"),
        "{open:?}"
    );
}

#[test]
fn videos_never_autoplay_inline() {
    let mut app = login();
    app.apply(user(UserAction::SelectChannel(TEXT)));
    let effects = app.apply(CoreEvent::Api(ApiResult::Messages {
        channel_id: TEXT,
        before: None,
        items: messages(),
    }));
    assert!(commands(&effects).is_empty(), "{effects:?}");
    assert!(app.chat.video.players.is_empty());
    assert!(video_player(&app, &attachment_target(VIDEOS, V1)).is_none());
    // A picture is not a video, and a GIFV embed plays only through its view.
    for target in [attachment_target(VIDEOS, PICTURE), gifv_target(0)] {
        let effects = app.apply(user(UserAction::PlayVideo(target)));
        assert!(commands(&effects).is_empty(), "{effects:?}");
    }
}

#[test]
fn two_videos_can_play_at_once() {
    let mut app = app();
    let a = play_opened(&mut app, attachment_target(VIDEOS, V1));
    let effects = app.apply(user(UserAction::PlayVideo(attachment_target(VIDEOS, V2))));
    // The first one is left alone.
    assert!(
        !commands(&effects)
            .iter()
            .any(|command| matches!(command, MediaCommand::Pause(id) | MediaCommand::Close(id) if *id == a)),
        "{effects:?}"
    );
    assert_eq!(
        state(&app, &attachment_target(VIDEOS, V1)),
        VideoState::Playing
    );
    assert_eq!(app.chat.video.players.len(), 2);
}

#[test]
fn opening_past_the_cap_closes_the_least_recently_used_paused() {
    let mut app = app();
    let targets = [
        attachment_target(VIDEOS, V1),
        attachment_target(VIDEOS, V2),
        attachment_target(VIDEOS, V3),
        attachment_target(MORE, V4),
    ];
    let ids: Vec<PlayerId> = targets
        .iter()
        .map(|target| play_opened(&mut app, *target))
        .collect();
    assert_eq!(MAX_VIDEO_PLAYERS, 4);
    // V3 then V2 paused: V2 is the most recent use, V3 the least recent paused one.
    app.apply(user(UserAction::PauseVideo(ids[2])));
    app.apply(user(UserAction::PauseVideo(ids[1])));
    let effects = app.apply(user(UserAction::PlayVideo(attachment_target(MORE, V5))));
    assert_eq!(closed(&effects), vec![ids[2]]);
    assert_eq!(opened(&effects).len(), 1);
    assert_eq!(app.chat.video.players.len(), MAX_VIDEO_PLAYERS);
    assert!(video_player(&app, &targets[2]).is_none());

    // All four playing: the least recently used playing one goes.
    app.apply(user(UserAction::PlayVideo(targets[1])));
    let effects = app.apply(user(UserAction::PlayVideo(VideoTarget::Embed {
        message_id: MORE,
        embed_index: 0,
    })));
    assert_eq!(closed(&effects), vec![ids[0]]);
}

#[test]
fn pause_play_seek_and_rate_emit_commands() {
    let mut app = app();
    let target = attachment_target(VIDEOS, V1);
    let id = play_opened(&mut app, target);
    let effects = app.apply(user(UserAction::PauseVideo(id)));
    assert_eq!(commands(&effects), vec![MediaCommand::Pause(id)]);
    assert_eq!(state(&app, &target), VideoState::Paused);
    let effects = app.apply(user(UserAction::PlayVideo(target)));
    assert_eq!(commands(&effects), vec![MediaCommand::Play(id)]);
    assert_eq!(state(&app, &target), VideoState::Playing);
    let effects = app.apply(user(UserAction::SeekVideo {
        id,
        to: Duration::from_secs(12),
    }));
    assert_eq!(
        commands(&effects),
        vec![MediaCommand::Seek {
            id,
            to: Duration::from_secs(12)
        }]
    );
    let mut rates = Vec::new();
    for _ in 0..4 {
        let effects = app.apply(user(UserAction::CycleVideoRate(id)));
        for command in commands(&effects) {
            if let MediaCommand::SetRate { id: rate_id, rate } = command {
                assert_eq!(rate_id, id);
                rates.push(rate);
            }
        }
    }
    assert_eq!(rates, vec![1.5, 2.0, 0.75, 1.0]);
    let effects = app.apply(user(UserAction::ToggleVideoFullscreen(id)));
    assert!(commands(&effects).is_empty());
    assert!(video_player(&app, &target).expect("player").fullscreen);
    let effects = app.apply(user(UserAction::CloseVideo(id)));
    assert_eq!(commands(&effects), vec![MediaCommand::Close(id)]);
    assert!(video_player(&app, &target).is_none());
}

#[test]
fn seek_by_and_percent_clamp_to_the_duration() {
    let mut app = app();
    let id = play_opened(&mut app, attachment_target(VIDEOS, V1));
    let seek = |effects: &[Effect]| {
        commands(effects)
            .into_iter()
            .find_map(|command| match command {
                MediaCommand::Seek { to, .. } => Some(to),
                _ => None,
            })
            .expect("a seek")
    };
    let effects = app.apply(user(UserAction::SeekVideoBy { id, delta: -10_000 }));
    assert_eq!(seek(&effects), Duration::ZERO);
    let effects = app.apply(user(UserAction::SeekVideoBy { id, delta: 5_000 }));
    assert_eq!(seek(&effects), Duration::from_secs(5));
    let effects = app.apply(user(UserAction::SeekVideoBy { id, delta: 600_000 }));
    assert_eq!(seek(&effects), Duration::from_secs(60));
    let effects = app.apply(user(UserAction::SeekVideoPercent { id, percent: 50 }));
    assert_eq!(seek(&effects), Duration::from_secs(30));
    let effects = app.apply(user(UserAction::SeekVideoPercent { id, percent: 250 }));
    assert_eq!(seek(&effects), Duration::from_secs(60));
    let effects = app.apply(user(UserAction::SeekVideo {
        id,
        to: Duration::from_secs(3600),
    }));
    assert_eq!(seek(&effects), Duration::from_secs(60));
}

#[test]
fn position_and_buffering_events_update_the_model() {
    let mut app = app();
    let target = attachment_target(VIDEOS, V1);
    let id = play_opened(&mut app, target);
    let model = video_player(&app, &target).expect("player");
    assert_eq!(model.duration, Some(Duration::from_secs(60)));
    assert!(model.has_audio);
    app.apply(media_event(MediaEvent::Position {
        id,
        position: Duration::from_millis(65_500),
    }));
    app.apply(media_event(MediaEvent::Buffering {
        id,
        buffering: true,
    }));
    let model = video_player(&app, &target).expect("player");
    assert_eq!(model.position, Duration::from_millis(65_500));
    assert_eq!(model.state, VideoState::Buffering);
    assert_eq!(model.time_text, "1:05 / 1:00");
    app.apply(media_event(MediaEvent::Buffering {
        id,
        buffering: false,
    }));
    assert_eq!(state(&app, &target), VideoState::Playing);
}

#[test]
fn ended_then_play_replays_from_zero() {
    let mut app = app();
    let target = attachment_target(VIDEOS, V1);
    let id = play_opened(&mut app, target);
    app.apply(media_event(MediaEvent::Ended(id)));
    assert_eq!(state(&app, &target), VideoState::Ended);
    let effects = app.apply(user(UserAction::PlayVideo(target)));
    assert_eq!(
        commands(&effects),
        vec![
            MediaCommand::Seek {
                id,
                to: Duration::ZERO
            },
            MediaCommand::Play(id)
        ]
    );
    let model = video_player(&app, &target).expect("player");
    assert_eq!(model.state, VideoState::Playing);
    assert_eq!(model.position, Duration::ZERO);
}

#[test]
fn failed_shows_open_in_browser() {
    let mut app = app();
    let target = attachment_target(VIDEOS, V1);
    let effects = app.apply(user(UserAction::PlayVideo(target)));
    let id = opened(&effects)[0];
    app.apply(media_event(MediaEvent::Failed {
        id,
        error: VideoError::Unsupported,
    }));
    assert_eq!(
        state(&app, &target),
        VideoState::Failed(VideoError::Unsupported)
    );
    // Playing again does not retry: the poster offers "Open in browser".
    let effects = app.apply(user(UserAction::PlayVideo(target)));
    assert!(commands(&effects).is_empty(), "{effects:?}");
}

#[test]
fn events_for_unknown_players_are_ignored() {
    let mut app = app();
    let before = app.chat.video.clone();
    let ghost = PlayerId(999);
    for event in [
        MediaEvent::Opened {
            id: ghost,
            duration: None,
            width: 1,
            height: 1,
            has_audio: false,
        },
        MediaEvent::Position {
            id: ghost,
            position: Duration::from_secs(1),
        },
        MediaEvent::Buffering {
            id: ghost,
            buffering: true,
        },
        MediaEvent::Ended(ghost),
        MediaEvent::Failed {
            id: ghost,
            error: VideoError::Network,
        },
    ] {
        let effects = app.apply(media_event(event));
        assert!(commands(&effects).is_empty());
    }
    assert_eq!(app.chat.video, before);
}

#[test]
fn gifv_plays_muted_and_looping_when_visible_with_autoplay() {
    let mut app = app();
    let effects = app.apply(gifv_view(0, true, false));
    let open = commands(&effects);
    let [
        MediaCommand::Open {
            id,
            url,
            kind,
            autoplay,
            looping,
            gain,
            ..
        },
    ] = open.as_slice()
    else {
        panic!("one open: {open:?}");
    };
    assert_eq!(url, "https://media.example/external/0.mp4");
    assert_eq!(*kind, VideoKind::Gifv);
    assert!(*autoplay && *looping);
    assert!(gain.abs() < f32::EPSILON);
    app.apply(media_event(MediaEvent::Opened {
        id: *id,
        duration: Some(Duration::from_secs(3)),
        width: 498,
        height: 280,
        has_audio: false,
    }));
    assert_eq!(gifv_playing(&app, &gifv_target(0)), Some(*id));
    // A GIFV loops: the end of a pass changes nothing.
    app.apply(media_event(MediaEvent::Ended(*id)));
    assert_eq!(gifv_playing(&app, &gifv_target(0)), Some(*id));
}

#[test]
fn gifv_needs_hover_without_autoplay() {
    let mut app = app();
    set_gif_auto_play(&mut app, false);
    let effects = app.apply(gifv_view(0, true, false));
    assert!(commands(&effects).is_empty(), "{effects:?}");
    let effects = app.apply(gifv_view(0, true, true));
    let id = opened(&effects)[0];
    app.apply(media_event(MediaEvent::Opened {
        id,
        duration: None,
        width: 498,
        height: 280,
        has_audio: false,
    }));
    let effects = app.apply(gifv_view(0, true, false));
    assert_eq!(commands(&effects), vec![MediaCommand::Pause(id)]);
    let effects = app.apply(gifv_view(0, true, true));
    assert_eq!(commands(&effects), vec![MediaCommand::Play(id)]);
}

#[test]
fn gifv_paused_while_the_window_is_unfocused() {
    let mut app = app();
    let id = opened(&app.apply(gifv_view(0, true, false)))[0];
    let effects = app.apply(user(UserAction::WindowFocus(false)));
    assert_eq!(commands(&effects), vec![MediaCommand::Pause(id)]);
    // Nothing new opens while unfocused.
    let effects = app.apply(gifv_view(1, true, false));
    assert!(opened(&effects).is_empty(), "{effects:?}");
    let effects = app.apply(user(UserAction::WindowFocus(true)));
    let commands = commands(&effects);
    assert!(commands.contains(&MediaCommand::Play(id)), "{commands:?}");
    assert_eq!(opened(&effects).len(), 1);
}

#[test]
fn gifv_paused_while_the_lightbox_is_open() {
    let mut app = app();
    let id = opened(&app.apply(gifv_view(0, true, false)))[0];
    let effects = app.apply(user(UserAction::OpenMedia {
        channel_id: TEXT,
        message_id: VIDEOS,
        index: 1,
    }));
    assert_eq!(commands(&effects), vec![MediaCommand::Pause(id)]);
    let effects = app.apply(user(UserAction::CloseMedia));
    assert_eq!(commands(&effects), vec![MediaCommand::Play(id)]);
}

#[test]
fn gifv_closed_when_it_leaves_the_view() {
    let mut app = app();
    let id = opened(&app.apply(gifv_view(0, true, false)))[0];
    let effects = app.apply(gifv_view(0, false, false));
    assert_eq!(commands(&effects), vec![MediaCommand::Close(id)]);
    assert!(app.chat.video.players.is_empty());
    assert!(app.chat.video.gifv_visible.is_empty());
}

#[test]
fn no_more_than_four_gifvs() {
    let mut app = app();
    assert_eq!(MAX_GIFV_PLAYERS, 4);
    // Reported bottom up: the first four in message order play.
    let mut ids = Vec::new();
    for n in (0..6).rev() {
        ids.extend(opened(&app.apply(gifv_view(n, true, false))));
    }
    let playing: Vec<VideoTarget> = (0..6)
        .map(gifv_target)
        .filter(|target| {
            app.chat
                .video
                .players
                .values()
                .any(|player| player.target == *target)
        })
        .collect();
    assert_eq!(playing, (0..4).map(gifv_target).collect::<Vec<_>>());
    assert_eq!(app.chat.video.players.len(), MAX_GIFV_PLAYERS);
    // GIFVs count separately from videos.
    play_opened(&mut app, attachment_target(VIDEOS, V1));
    assert_eq!(app.chat.video.players.len(), MAX_GIFV_PLAYERS + 1);
    // The first one scrolls out: the fifth gets a player.
    let effects = app.apply(gifv_view(0, false, false));
    assert_eq!(closed(&effects).len(), 1);
    assert_eq!(opened(&effects).len(), 1);
    assert!(
        app.chat
            .video
            .players
            .values()
            .any(|player| player.target == gifv_target(4))
    );
}

#[test]
fn lightbox_video_autoplays_from_the_inline_position() {
    let mut app = app();
    let inline = attachment_target(VIDEOS, V2);
    let id = play_opened(&mut app, inline);
    app.apply(media_event(MediaEvent::Position {
        id,
        position: Duration::from_secs(7),
    }));
    // V2 is the second media item of `VIDEOS` (after V1; the picture is the second).
    let effects = app.apply(user(UserAction::OpenMedia {
        channel_id: TEXT,
        message_id: VIDEOS,
        index: 2,
    }));
    let commands = commands(&effects);
    assert!(commands.contains(&MediaCommand::Pause(id)), "{commands:?}");
    let open: Vec<_> = commands
        .iter()
        .filter_map(|command| match command {
            MediaCommand::Open {
                url,
                autoplay,
                start,
                kind,
                ..
            } => Some((url.clone(), *autoplay, *start, *kind)),
            _ => None,
        })
        .collect();
    assert_eq!(
        open,
        vec![(
            format!("https://media.example/attachments/{V2}/2.webm?sig=1"),
            true,
            Duration::from_secs(7),
            VideoKind::Video
        )]
    );
    assert_eq!(state(&app, &inline), VideoState::Paused);
    assert!(
        video_player(
            &app,
            &VideoTarget::Lightbox {
                message_id: VIDEOS,
                index: 2
            }
        )
        .is_some()
    );
    // A picture in the lightbox has no player.
    let effects = app.apply(user(UserAction::OpenMedia {
        channel_id: TEXT,
        message_id: VIDEOS,
        index: 1,
    }));
    assert_eq!(closed(&effects).len(), 1);
    assert!(opened(&effects).is_empty());
}

#[test]
fn closing_the_lightbox_closes_its_player() {
    let mut app = app();
    let effects = app.apply(user(UserAction::OpenMedia {
        channel_id: TEXT,
        message_id: VIDEOS,
        index: 0,
    }));
    let id = opened(&effects)[0];
    let effects = app.apply(user(UserAction::CloseMedia));
    assert_eq!(commands(&effects), vec![MediaCommand::Close(id)]);
    assert!(app.chat.video.players.is_empty());
}

#[test]
fn hidden_window_holds_and_resumes_videos() {
    let mut app = app();
    let a = play_opened(&mut app, attachment_target(VIDEOS, V1));
    let b = play_opened(&mut app, attachment_target(VIDEOS, V2));
    app.apply(user(UserAction::PauseVideo(b)));
    let effects = app.apply(user(UserAction::WindowVisible(false)));
    assert_eq!(commands(&effects), vec![MediaCommand::Pause(a)]);
    assert!(app.chat.video.held);
    let effects = app.apply(user(UserAction::WindowVisible(true)));
    // Only what the hold paused resumes.
    assert_eq!(commands(&effects), vec![MediaCommand::Play(a)]);
    assert!(!app.chat.video.held);
    assert_eq!(
        state(&app, &attachment_target(VIDEOS, V2)),
        VideoState::Paused
    );
}

#[test]
fn leaving_the_channel_closes_its_players() {
    let mut app = app();
    let a = play_opened(&mut app, attachment_target(VIDEOS, V1));
    let g = opened(&app.apply(gifv_view(0, true, false)))[0];
    let effects = app.apply(user(UserAction::SelectChannel(OTHER)));
    let mut gone = closed(&effects);
    gone.sort();
    let mut expected = vec![a, g];
    expected.sort();
    assert_eq!(gone, expected);
    assert!(app.chat.video.players.is_empty());
    assert!(app.chat.video.gifv_visible.is_empty());
}

#[test]
fn deleted_message_closes_its_players() {
    let mut app = app();
    let a = play_opened(&mut app, attachment_target(VIDEOS, V1));
    let b = play_opened(&mut app, attachment_target(MORE, V4));
    let effects = app.apply(CoreEvent::Gateway(GatewayEvent::MessageDelete {
        id: VIDEOS,
        channel_id: TEXT,
        guild_id: None,
    }));
    assert_eq!(closed(&effects), vec![a]);
    assert!(app.chat.video.players.contains_key(&b));
}

#[test]
fn volume_and_mute_apply_to_open_videos_not_gifvs() {
    let mut app = app();
    let a = play_opened(&mut app, attachment_target(VIDEOS, V1));
    let g = opened(&app.apply(gifv_view(0, true, false)))[0];
    let gains = |effects: &[Effect]| -> Vec<(PlayerId, f32)> {
        commands(effects)
            .into_iter()
            .filter_map(|command| match command {
                MediaCommand::SetGain { id, gain } => Some((id, gain)),
                _ => None,
            })
            .collect()
    };
    let effects = app.apply(user(UserAction::SetMediaVolume(0.5)));
    let set = gains(&effects);
    assert_eq!(set.len(), 1, "{set:?}");
    assert_eq!(set[0].0, a);
    assert!((set[0].1 - 0.5_f32.powf(2.8)).abs() < 1e-6);
    assert!(!set.iter().any(|(id, _)| *id == g));
    // Saved in the local settings, once its delay is over (`media_volume_save_is_debounced`).
    let (timer, _) = volume_timer(&effects).expect("a save timer");
    assert_eq!(
        saved_media(&app.apply(CoreEvent::Timer(timer))),
        Some(MediaVolume {
            volume: 0.5,
            muted: false
        })
    );
    let effects = app.apply(user(UserAction::ToggleMediaMute));
    assert_eq!(gains(&effects), vec![(a, 0.0)]);
    assert!(app.chat.video.volume.muted);
    let effects = app.apply(user(UserAction::ToggleMediaMute));
    assert_eq!(gains(&effects).len(), 1);
    assert!(!app.chat.video.volume.muted);
    // Volume 0 mutes; unmuting goes back to the last audible volume.
    app.apply(user(UserAction::SetMediaVolume(0.0)));
    assert!(app.chat.video.volume.muted);
    app.apply(user(UserAction::ToggleMediaMute));
    assert_eq!(
        app.chat.video.volume,
        MediaVolume {
            volume: 0.5,
            muted: false
        }
    );
    let model = video_player(&app, &attachment_target(VIDEOS, V1)).expect("player");
    assert!((model.volume - 0.5).abs() < f32::EPSILON);
    assert!(!model.muted);
}

/// The save timer a volume change started.
fn volume_timer(effects: &[Effect]) -> Option<(flaxative_core::TimerId, Duration)> {
    effects.iter().find_map(|effect| match effect {
        Effect::Schedule { id, after } if *after == VOLUME_SAVE_DELAY => Some((*id, *after)),
        _ => None,
    })
}

/// The media volume the effects write to the settings file.
fn saved_media(effects: &[Effect]) -> Option<MediaVolume> {
    effects.iter().find_map(|effect| match effect {
        Effect::Persist(PersistOp::SaveMachineSettings(settings)) => Some(settings.media),
        _ => None,
    })
}

/// Each volume step (a held key, a dragged slider) or mute toggle applies at once but the
/// settings file is written once, [`VOLUME_SAVE_DELAY`] after the last change (#427).
#[test]
fn media_volume_save_is_debounced() {
    let mut app = app();
    play_opened(&mut app, attachment_target(VIDEOS, V1));
    assert_eq!(VOLUME_SAVE_DELAY, Duration::from_millis(500));
    let mut timers = Vec::new();
    for step in [0.9, 0.8, 0.7] {
        let effects = app.apply(user(UserAction::SetMediaVolume(step)));
        assert_eq!(saved_media(&effects), None, "no write per step");
        timers.push(volume_timer(&effects).expect("a save timer").0);
    }
    let effects = app.apply(user(UserAction::ToggleMediaMute));
    assert_eq!(saved_media(&effects), None, "no write per toggle");
    timers.push(volume_timer(&effects).expect("a save timer").0);

    // An earlier timer firing writes nothing: only the last one counts.
    for earlier in &timers[..timers.len() - 1] {
        assert_eq!(saved_media(&app.apply(CoreEvent::Timer(*earlier))), None);
    }
    let last = *timers.last().expect("timers");
    assert_eq!(
        saved_media(&app.apply(CoreEvent::Timer(last))),
        Some(MediaVolume {
            volume: 0.7,
            muted: true
        })
    );
    // Fired once: the same timer again writes nothing.
    assert_eq!(saved_media(&app.apply(CoreEvent::Timer(last))), None);

    // Changed and back before the delay is over: the file already holds it, nothing to write.
    app.apply(user(UserAction::ToggleMediaMute));
    let effects = app.apply(user(UserAction::ToggleMediaMute));
    let (timer, _) = volume_timer(&effects).expect("a save timer");
    assert_eq!(saved_media(&app.apply(CoreEvent::Timer(timer))), None);
}

#[test]
fn saved_media_volume_is_loaded() {
    let mut app = App::new(CoreConfig::new(
        Url::parse("https://fluxer.forked.io").expect("instance URL"),
    ));
    let mut settings = flaxative_core::LocalSettings::new(Uuid::nil(), "t".repeat(32));
    settings.media = MediaVolume {
        volume: 0.25,
        muted: true,
    };
    app.apply(CoreEvent::Persisted(PersistResult::Loaded {
        token: None,
        settings,
        cached_ready: None,
    }));
    assert_eq!(
        app.chat.video.volume,
        MediaVolume {
            volume: 0.25,
            muted: true
        }
    );
}

#[test]
fn media_gain_matches_the_original_curve() {
    let gain = |volume: f32, muted: bool| MediaVolume { volume, muted }.media_gain();
    assert!(gain(0.0, false).abs() < f32::EPSILON);
    assert!(gain(-1.0, false).abs() < f32::EPSILON);
    assert!(gain(f32::NAN, false).abs() < f32::EPSILON);
    assert!((gain(1.0, false) - 1.0).abs() < f32::EPSILON);
    assert!((gain(2.0, false) - 1.0).abs() < f32::EPSILON);
    assert!((gain(0.5, false) - 0.143_587_4).abs() < 1e-6);
    assert!(gain(1.0, true).abs() < f32::EPSILON);
    assert_eq!(
        MediaVolume::default(),
        MediaVolume {
            volume: 1.0,
            muted: false
        }
    );
}

#[test]
fn media_time_format_matches_the_original() {
    let secs = Duration::from_secs;
    assert_eq!(format_media_time(secs(0), None), "0:00 / 0:00");
    assert_eq!(
        format_media_time(Duration::from_millis(9_999), Some(secs(59))),
        "0:09 / 0:59"
    );
    assert_eq!(format_media_time(secs(61), Some(secs(600))), "1:01 / 10:00");
    assert_eq!(
        format_media_time(secs(65), Some(secs(3723))),
        "1:05 / 1:02:03"
    );
    assert_eq!(
        format_media_time(secs(36_000), Some(secs(36_001))),
        "10:00:00 / 10:00:01"
    );
}

/// A thread of `TEXT` (`THREAD_CREATE`), the viewer a member.
const THREAD: Snowflake = Snowflake(1_554_260_000_000_000_010);
/// Messages loaded outside `TEXT`: one with a video attachment, one with a GIFV.
const ELSEWHERE: Snowflake = Snowflake(1_554_250_000_000_000_040);
const ELSEWHERE_GIF: Snowflake = Snowflake(1_554_250_000_000_000_041);
const V6: Snowflake = Snowflake(1_554_250_000_000_000_141);

/// Loads, into `channel`, a message with the video `V6` and one with a GIFV.
fn load_elsewhere(app: &mut App, channel: Snowflake) {
    let mut items = vec![
        message(ELSEWHERE_GIF, vec![], vec![gifv_embed(9)]),
        message(
            ELSEWHERE,
            vec![attachment(V6, "6.mp4", "video/mp4")],
            vec![],
        ),
    ];
    for item in &mut items {
        item.channel_id = channel;
    }
    app.apply(CoreEvent::Api(ApiResult::Messages {
        channel_id: channel,
        before: None,
        items,
    }));
}

fn open_thread_panel(app: &mut App) {
    app.apply(CoreEvent::Gateway(
        GatewayEvent::from_dispatch(
            "THREAD_CREATE",
            json!({
                "id": THREAD.to_string(),
                "type": 11,
                "guild_id": "1554245914976059392",
                "parent_id": TEXT.to_string(),
                "owner_id": ADA.to_string(),
                "name": "videos",
                "last_message_id": null,
                "last_pin_timestamp": null,
                "rate_limit_per_user": 0,
                "flags": 0,
                "thread_metadata": {
                    "archived": false,
                    "auto_archive_duration": 4320,
                    "archive_timestamp": "2026-11-12T09:35:00.000Z",
                    "locked": false,
                    "create_timestamp": "2026-11-12T09:35:00.000Z"
                },
                "message_count": 2,
                "total_message_sent": 2,
                "member_count": 1
            }),
        )
        .expect("typed dispatch"),
    ));
    app.apply(user(UserAction::OpenThread(THREAD)));
    assert_eq!(app.chat.threads.open_panel, Some(THREAD));
}

#[test]
fn lightbox_on_another_channel_keeps_its_player() {
    let mut app = app();
    // `OTHER` was read, then `TEXT` selected again: its messages stay loaded.
    app.apply(user(UserAction::SelectChannel(OTHER)));
    load_elsewhere(&mut app, OTHER);
    app.apply(user(UserAction::SelectChannel(TEXT)));
    assert_eq!(app.ui.selected_channel, Some(TEXT));
    let effects = app.apply(user(UserAction::OpenMedia {
        channel_id: OTHER,
        message_id: ELSEWHERE,
        index: 0,
    }));
    let ids = opened(&effects);
    assert_eq!(ids.len(), 1, "{effects:?}");
    assert!(closed(&effects).is_empty(), "{effects:?}");
    let id = ids[0];
    for event in [
        MediaEvent::Opened {
            id,
            duration: Some(Duration::from_secs(60)),
            width: 1280,
            height: 720,
            has_audio: true,
        },
        MediaEvent::Position {
            id,
            position: Duration::from_secs(1),
        },
        MediaEvent::Position {
            id,
            position: Duration::from_secs(2),
        },
    ] {
        let effects = app.apply(media_event(event));
        assert!(commands(&effects).is_empty(), "{effects:?}");
    }
    let lightbox = VideoTarget::Lightbox {
        message_id: ELSEWHERE,
        index: 0,
    };
    let model = video_player(&app, &lightbox).expect("the lightbox player");
    assert_eq!(model.id, id);
    assert_eq!(model.position, Duration::from_secs(2));
    // Closing the lightbox closes it.
    let effects = app.apply(user(UserAction::CloseMedia));
    assert_eq!(commands(&effects), vec![MediaCommand::Close(id)]);
}

#[test]
fn thread_panel_videos_and_gifvs_play() {
    let mut app = app();
    open_thread_panel(&mut app);
    load_elsewhere(&mut app, THREAD);
    let video = attachment_target(ELSEWHERE, V6);
    let id = play_opened(&mut app, video);
    let effects = app.apply(media_event(MediaEvent::Position {
        id,
        position: Duration::from_secs(3),
    }));
    assert!(commands(&effects).is_empty(), "{effects:?}");
    assert_eq!(state(&app, &video), VideoState::Playing);
    let gifv = VideoTarget::Embed {
        message_id: ELSEWHERE_GIF,
        embed_index: 0,
    };
    let effects = app.apply(user(UserAction::GifvView {
        target: gifv,
        url: "https://media.example/external/9.mp4".to_owned(),
        visible: true,
        hovered: false,
    }));
    let g = opened(&effects);
    assert_eq!(g.len(), 1, "{effects:?}");
    assert!(app.chat.video.gifv_visible.contains_key(&gifv));
    // Closing the panel closes its players.
    let effects = app.apply(user(UserAction::CloseThread));
    let mut gone = closed(&effects);
    gone.sort();
    let mut expected = vec![id, g[0]];
    expected.sort();
    assert_eq!(gone, expected);
    assert!(app.chat.video.gifv_visible.is_empty());
}

#[test]
fn unmuting_at_zero_restores_the_loaded_volume() {
    let mut settings = flaxative_core::LocalSettings::new(Uuid::nil(), "t".repeat(32));
    settings.media = MediaVolume {
        volume: 0.5,
        muted: false,
    };
    let mut app = login_with(settings);
    assert!((app.chat.video.volume.volume - 0.5).abs() < f32::EPSILON);
    app.apply(user(UserAction::SetMediaVolume(0.0)));
    assert!(app.chat.video.volume.muted);
    app.apply(user(UserAction::ToggleMediaMute));
    assert_eq!(
        app.chat.video.volume,
        MediaVolume {
            volume: 0.5,
            muted: false
        }
    );
}

#[test]
fn lightbox_hand_off_never_closes_the_inline_player() {
    let mut app = app();
    let first = play_opened(&mut app, attachment_target(VIDEOS, V1));
    let second = play_opened(&mut app, attachment_target(VIDEOS, V2));
    play_opened(&mut app, attachment_target(VIDEOS, V3));
    play_opened(&mut app, attachment_target(MORE, V4));
    app.apply(user(UserAction::PauseVideo(second)));
    // V1 is the first media item of `VIDEOS`: its inline player hands over and stays open.
    let effects = app.apply(user(UserAction::OpenMedia {
        channel_id: TEXT,
        message_id: VIDEOS,
        index: 0,
    }));
    assert_eq!(closed(&effects), vec![second], "{effects:?}");
    assert!(app.chat.video.players.contains_key(&first));
    assert_eq!(
        state(&app, &attachment_target(VIDEOS, V1)),
        VideoState::Paused
    );
}

/// #1228: a GIFV follows the motion rule every animated image follows
/// (`settings_pages::motion`; `useShouldAnimate.ts` `resolveShouldAnimateDecision`): with
/// motion reduced it plays only while hovered, unless "Automatically play GIFs" is kept
/// under reduced motion; the system's answer counts while "Sync with system" is on.
#[test]
fn gifv_follows_reduced_motion_and_its_keep_switch() {
    use flaxative_core::settings::{LocalChange, SettingsAction};
    let mut app = app();
    let id = opened(&app.apply(gifv_view(0, true, false)))[0];
    app.apply(media_event(MediaEvent::Opened {
        id,
        duration: None,
        width: 498,
        height: 280,
        has_audio: false,
    }));
    // The system asks for reduced motion ("Sync with system" is on by default).
    let effects = app.apply(user(UserAction::SystemReducedMotion(Some(true))));
    assert_eq!(commands(&effects), vec![MediaCommand::Pause(id)]);
    // Hovered, it plays.
    let effects = app.apply(gifv_view(0, true, true));
    assert_eq!(commands(&effects), vec![MediaCommand::Play(id)]);
    let effects = app.apply(gifv_view(0, true, false));
    assert_eq!(commands(&effects), vec![MediaCommand::Pause(id)]);
    // "Automatically play GIFs" kept under reduced motion.
    let effects = app.apply(user(UserAction::Settings(SettingsAction::Local(
        LocalChange::KeepGifAutoPlay(true),
    ))));
    assert!(
        commands(&effects).contains(&MediaCommand::Play(id)),
        "{effects:?}"
    );
    // Without the keep, the manual "Reduce motion" with sync off does the same.
    app.apply(user(UserAction::Settings(SettingsAction::Local(
        LocalChange::KeepGifAutoPlay(false),
    ))));
    app.apply(user(UserAction::SystemReducedMotion(Some(false))));
    assert_eq!(state(&app, &gifv_target(0)), VideoState::Playing);
    app.apply(user(UserAction::Settings(SettingsAction::Local(
        LocalChange::SyncReducedMotion(false),
    ))));
    let effects = app.apply(user(UserAction::Settings(SettingsAction::Local(
        LocalChange::ReducedMotion(true),
    ))));
    assert_eq!(commands(&effects), vec![MediaCommand::Pause(id)]);
}

/// #1228: with "Stay fully interactive when unfocused" on, GIFVs go on playing behind
/// another window (`getAnimatedMediaPlaybackAllowed`), and new ones open.
#[test]
fn gifv_plays_unfocused_when_staying_interactive() {
    use flaxative_core::settings::{PrefsChange, SettingsAction};
    let mut app = app();
    app.apply(user(UserAction::Settings(SettingsAction::WritePrefs(
        vec![PrefsChange::StayInteractiveWhenUnfocused(true)],
    ))));
    let id = opened(&app.apply(gifv_view(0, true, false)))[0];
    app.apply(media_event(MediaEvent::Opened {
        id,
        duration: None,
        width: 498,
        height: 280,
        has_audio: false,
    }));
    let effects = app.apply(user(UserAction::WindowFocus(false)));
    assert!(commands(&effects).is_empty(), "{effects:?}");
    let effects = app.apply(gifv_view(1, true, false));
    assert_eq!(opened(&effects).len(), 1, "{effects:?}");
}

/// A GIFV embed opens the lightbox (#475): its clip plays there muted and looping, apart from
/// the GIFVs in view, and closes with it.
#[test]
fn embed_gifv_lightbox_plays_muted_and_looping() {
    let mut app = app();
    let effects = app.apply(user(UserAction::OpenEmbedMedia {
        channel_id: TEXT,
        message_id: GIFS[0],
        embed_index: 0,
        index: 0,
    }));
    let open = commands(&effects);
    let [
        MediaCommand::Open {
            id,
            url,
            kind,
            looping,
            gain,
            ..
        },
    ] = open.as_slice()
    else {
        panic!("one open: {open:?}");
    };
    assert_eq!(url, "https://media.example/external/0.mp4");
    assert_eq!(*kind, VideoKind::Gifv);
    assert!(*looping);
    assert!(gain.abs() < f32::EPSILON);
    let target = VideoTarget::EmbedLightbox {
        message_id: GIFS[0],
        embed_index: 0,
        index: 0,
    };
    app.apply(media_event(MediaEvent::Opened {
        id: *id,
        duration: Some(Duration::from_secs(3)),
        width: 498,
        height: 280,
        has_audio: false,
    }));
    assert_eq!(gifv_playing(&app, &target), Some(*id));
    // The GIFVs in view do not close it (they wait while the lightbox is open).
    let effects = app.apply(gifv_view(1, true, false));
    assert!(!closed(&effects).contains(id), "{effects:?}");
    // Asking to play it does not open an attachment's video instead.
    let effects = app.apply(user(UserAction::PlayVideo(target)));
    assert!(opened(&effects).is_empty(), "{effects:?}");
    let effects = app.apply(user(UserAction::CloseMedia));
    assert_eq!(closed(&effects), vec![*id]);
}
