//! Audio attachments through the media player (Daily use plan, Task 25; spec §3.9, §17 Q5):
//! any length, a reported position, seek, playback rate, a stop that releases the player, one
//! attachment at a time; volume and mute shared with the video players.

use std::time::Duration;

use flaxative_core::chat::media::{
    AUDIO_PLAYBACK_RATES, AudioPlayerModel, PlaybackRates, VOICE_PLAYBACK_RATES,
};
use flaxative_core::chat::{MAX_VIDEO_PLAYERS, MediaCommand, MediaEvent, PlayerId, VideoTarget};
use flaxative_core::persist::{LocalSettings, PersistOp, PersistResult};
use flaxative_core::selectors::audio_player;
use flaxative_core::voice::AudioCommand;
use flaxative_core::{ApiRequest, ApiResult, App, Auth, CoreConfig, CoreEvent, Effect, UserAction};
use fluxer_proto::{GatewayEvent, LoginResponse, Message, ReadyPayload, Snowflake, WellKnown};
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
/// A message with a three-minute song, a short clip and four videos.
const MESSAGE: Snowflake = Snowflake(1_554_250_000_000_000_002);
const SONG: Snowflake = Snowflake(1_554_250_000_000_000_101);
const CLIP: Snowflake = Snowflake(1_554_250_000_000_000_102);
const VIDEOS: [Snowflake; 4] = [
    Snowflake(1_554_250_000_000_000_201),
    Snowflake(1_554_250_000_000_000_202),
    Snowflake(1_554_250_000_000_000_203),
    Snowflake(1_554_250_000_000_000_204),
];
/// A voice message (`VOICE_MESSAGE` flag, audio with a waveform).
const VOICE_MESSAGE: Snowflake = Snowflake(1_554_250_000_000_000_003);
const VOICE: Snowflake = Snowflake(1_554_250_000_000_000_301);

const SONG_LENGTH: Duration = Duration::from_secs(180);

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
        "url": format!("https://media.example/attachments/{id}/{filename}"),
        "proxy_url": format!("https://media.example/attachments/{id}/{filename}?proxy"),
    })
}

fn message() -> Message {
    let mut song = attachment(SONG, "song.ogg", "audio/ogg");
    song["duration"] = json!(180.0);
    let mut attachments = vec![song, attachment(CLIP, "clip.mp3", "audio/mpeg")];
    for (index, id) in VIDEOS.iter().enumerate() {
        attachments.push(attachment(*id, &format!("{index}.mp4"), "video/mp4"));
    }
    serde_json::from_value(json!({
        "id": MESSAGE.to_string(),
        "channel_id": TEXT.to_string(),
        "author": {"id": ADA.to_string(), "username": "ada", "discriminator": "0000"},
        "type": 0,
        "content": "",
        "timestamp": "2026-11-11T14:00:00.000Z",
        "attachments": attachments,
    }))
    .expect("message")
}

fn voice_message() -> Message {
    let mut voice = attachment(VOICE, "voice-message.ogg", "audio/ogg");
    voice["duration"] = json!(4.2);
    voice["waveform"] = json!("AAAAgID/");
    serde_json::from_value(json!({
        "id": VOICE_MESSAGE.to_string(),
        "channel_id": TEXT.to_string(),
        "author": {"id": ADA.to_string(), "username": "ada", "discriminator": "0000"},
        "type": 0,
        "flags": 8192,
        "content": "",
        "timestamp": "2026-11-11T14:01:00.000Z",
        "attachments": [voice],
    }))
    .expect("voice message")
}

/// Logged in, `READY` received, `TEXT` open with both messages loaded.
fn app() -> App {
    app_with(LocalSettings::new(Uuid::nil(), "t".repeat(32)))
}

/// [`app`], from `settings` loaded at startup.
fn app_with(settings: LocalSettings) -> App {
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
    app.apply(user(UserAction::SelectChannel(TEXT)));
    app.apply(CoreEvent::Api(ApiResult::Messages {
        channel_id: TEXT,
        before: None,
        items: vec![voice_message(), message()],
    }));
    app
}

fn user(action: UserAction) -> CoreEvent {
    CoreEvent::User(action)
}

fn play(message_id: Snowflake, attachment_id: Snowflake) -> CoreEvent {
    user(UserAction::PlayAttachment {
        message_id,
        attachment_id,
    })
}

fn seek(attachment_id: Snowflake, fraction: f32) -> CoreEvent {
    user(UserAction::SeekAttachment {
        message_id: MESSAGE,
        attachment_id,
        fraction,
    })
}

fn cycle(message_id: Snowflake, attachment_id: Snowflake) -> CoreEvent {
    user(UserAction::CycleAttachmentRate {
        message_id,
        attachment_id,
    })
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

/// The one player `effects` open: its id, URL and start.
fn opened(effects: &[Effect]) -> (PlayerId, String, Duration, f32) {
    let opens: Vec<_> = commands(effects)
        .into_iter()
        .filter_map(|command| match command {
            MediaCommand::Open {
                id,
                url,
                autoplay,
                looping,
                start,
                gain,
                ..
            } => {
                assert!(autoplay && !looping);
                Some((id, url, start, gain))
            }
            _ => None,
        })
        .collect();
    assert_eq!(opens.len(), 1, "{effects:?}");
    opens.into_iter().next().expect("one open")
}

fn opened_event(id: PlayerId, duration: Option<Duration>) -> CoreEvent {
    CoreEvent::Media(MediaEvent::Opened {
        id,
        duration,
        width: 0,
        height: 0,
        has_audio: true,
    })
}

fn model(app: &App, attachment_id: Snowflake) -> AudioPlayerModel {
    let message_id = if attachment_id == VOICE {
        VOICE_MESSAGE
    } else {
        MESSAGE
    };
    audio_player(app, message_id, attachment_id)
}

#[test]
fn play_long_audio_opens_player_not_clip() {
    let mut app = app();
    let idle = model(&app, SONG);
    assert!(!idle.playing);
    assert_eq!(idle.position, Duration::ZERO);
    // The length the server gave, before anything is open.
    assert_eq!(idle.duration, Some(SONG_LENGTH));
    assert!((idle.rate - 1.0).abs() < f32::EPSILON);
    assert!((idle.volume - 1.0).abs() < f32::EPSILON);
    assert!(!idle.muted);

    let effects = app.apply(play(MESSAGE, SONG));
    // A media-playback session streams it (by range, as videos do): no download of the whole
    // file into the clip cache, no clip.
    assert!(
        !effects.iter().any(|effect| matches!(
            effect,
            Effect::Api {
                req: ApiRequest::FetchMedia { .. },
                ..
            } | Effect::Audio(AudioCommand::PlayClip { .. })
        )),
        "{effects:?}"
    );
    let (id, url, start, gain) = opened(&effects);
    assert!(url.ends_with("/song.ogg?proxy"), "the proxy URL: {url}");
    assert_eq!(start, Duration::ZERO);
    assert!((gain - 1.0).abs() < f32::EPSILON);
    assert!(model(&app, SONG).playing, "playing while it opens");
    // Asking again while it plays changes nothing.
    assert!(commands(&app.apply(play(MESSAGE, SONG))).is_empty());

    app.apply(opened_event(id, Some(Duration::from_millis(180_250))));
    let playing = model(&app, SONG);
    assert!(playing.playing);
    assert_eq!(playing.duration, Some(Duration::from_millis(180_250)));
    // Other attachments are idle.
    assert!(!model(&app, CLIP).playing);

    // Past the old 30 s clip cap.
    app.apply(CoreEvent::Media(MediaEvent::Position {
        id,
        position: Duration::from_secs(95),
    }));
    assert_eq!(model(&app, SONG).position, Duration::from_secs(95));
    assert!(model(&app, SONG).playing);

    // The video players' events are not the attachment's, and its are not theirs.
    assert!(app.chat.video.players.is_empty());
}

#[test]
fn seek_and_position_reported() {
    let mut app = app();
    let (id, ..) = opened(&app.apply(play(MESSAGE, SONG)));
    // Before the player knows the length, the server's is used.
    let effects = app.apply(seek(SONG, 0.25));
    assert_eq!(
        commands(&effects),
        vec![MediaCommand::Seek {
            id,
            to: Duration::from_secs(45)
        }]
    );
    assert_eq!(model(&app, SONG).position, Duration::from_secs(45));

    app.apply(opened_event(id, Some(Duration::from_secs(200))));
    let effects = app.apply(seek(SONG, 0.5));
    assert_eq!(
        commands(&effects),
        vec![MediaCommand::Seek {
            id,
            to: Duration::from_secs(100)
        }]
    );
    // Out of range is clamped; NaN is ignored.
    let effects = app.apply(seek(SONG, 1.5));
    assert_eq!(
        commands(&effects),
        vec![MediaCommand::Seek {
            id,
            to: Duration::from_secs(200)
        }]
    );
    let effects = app.apply(seek(SONG, -1.0));
    assert_eq!(
        commands(&effects),
        vec![MediaCommand::Seek {
            id,
            to: Duration::ZERO
        }]
    );
    assert!(commands(&app.apply(seek(SONG, f32::NAN))).is_empty());
    // Another attachment, not playing, does not seek this one.
    assert!(commands(&app.apply(seek(CLIP, 0.5))).is_empty());

    // The runtime reports where it is.
    app.apply(CoreEvent::Media(MediaEvent::Position {
        id,
        position: Duration::from_millis(61_500),
    }));
    assert_eq!(model(&app, SONG).position, Duration::from_millis(61_500));
    // A position of another player is not this one's.
    app.apply(CoreEvent::Media(MediaEvent::Position {
        id: PlayerId(id.0 + 1),
        position: Duration::from_secs(1),
    }));
    assert_eq!(model(&app, SONG).position, Duration::from_millis(61_500));
}

/// Seeking an attachment that does not play sets where its player starts, a share of the
/// server's length, as the original seeks its preloaded element (#577).
#[test]
fn seek_before_playing_sets_the_start() {
    let mut app = app();
    let effects = app.apply(seek(SONG, 0.25));
    assert!(commands(&effects).is_empty(), "{effects:?}");
    let idle = model(&app, SONG);
    assert!(!idle.playing);
    assert_eq!(idle.position, Duration::from_secs(45));
    // Sought again: the last one counts.
    app.apply(seek(SONG, 0.5));
    assert_eq!(model(&app, SONG).position, Duration::from_secs(90));
    let (id, _, start, _) = opened(&app.apply(play(MESSAGE, SONG)));
    assert_eq!(start, Duration::from_secs(90));
    assert_eq!(model(&app, SONG).position, Duration::from_secs(90));
    // The start is used once: stopped and played again, it starts at 0 as before.
    app.apply(opened_event(id, Some(SONG_LENGTH)));
    app.apply(user(UserAction::StopAttachment));
    let (_, _, start, _) = opened(&app.apply(play(MESSAGE, SONG)));
    assert_eq!(start, Duration::ZERO);
    // Without a server length there is no share to seek to.
    app.apply(user(UserAction::StopAttachment));
    assert!(commands(&app.apply(seek(CLIP, 0.5))).is_empty());
    assert_eq!(model(&app, CLIP).position, Duration::ZERO);
    let (_, _, start, _) = opened(&app.apply(play(MESSAGE, CLIP)));
    assert_eq!(start, Duration::ZERO);
}

#[test]
fn rate_cycle_audio_and_voice() {
    // `AUDIO_PLAYBACK_RATES` of `MediaConstants.ts:3`, `VOICE_PLAYBACK_RATE_STEPS` of
    // `VoiceMessagePlayer.tsx:38`.
    assert_eq!(AUDIO_PLAYBACK_RATES, [1.0, 1.5, 2.0, 0.75]);
    assert_eq!(VOICE_PLAYBACK_RATES, [0.75, 1.0, 1.5, 2.0]);

    let mut app = app();
    let (id, ..) = opened(&app.apply(play(MESSAGE, SONG)));
    let mut seen = Vec::new();
    for _ in 0..4 {
        let effects = app.apply(cycle(MESSAGE, SONG));
        let [MediaCommand::SetRate { id: set, rate }] = commands(&effects)[..] else {
            panic!("one rate change: {effects:?}");
        };
        assert_eq!(set, id);
        assert!((model(&app, SONG).rate - rate).abs() < f32::EPSILON);
        seen.push(rate);
    }
    assert_eq!(seen, vec![1.5, 2.0, 0.75, 1.0]);

    // A voice message steps through its own list: from 1, the next of `[0.75, 1, 1.5, 2]`.
    let mut seen = Vec::new();
    for _ in 0..4 {
        app.apply(cycle(VOICE_MESSAGE, VOICE));
        seen.push(model(&app, VOICE).rate);
    }
    assert_eq!(seen, vec![1.5, 2.0, 0.75, 1.0]);

    // A rate chosen before playing is applied when the player opens.
    app.apply(cycle(VOICE_MESSAGE, VOICE));
    let effects = app.apply(play(VOICE_MESSAGE, VOICE));
    let (voice, ..) = opened(&effects);
    assert!(
        commands(&effects).contains(&MediaCommand::SetRate {
            id: voice,
            rate: 1.5
        }),
        "{effects:?}"
    );
    assert!((model(&app, VOICE).rate - 1.5).abs() < f32::EPSILON);
    // Unknown attachments have no rate.
    assert!(
        app.apply(cycle(MESSAGE, Snowflake(42)))
            .iter()
            .all(|effect| !matches!(effect, Effect::Media(_)))
    );
}

/// One rate per kind, as `useMediaPlayer.ts` keeps them (`fluxer:media:playbackRates`): the
/// rate chosen on one audio file applies to every other audio file, not to voice messages,
/// and it is saved and read back at the next start (#575).
#[test]
fn rate_is_kept_per_kind_and_saved() {
    let mut app = app();
    let effects = app.apply(cycle(MESSAGE, SONG));
    assert!((model(&app, SONG).rate - 1.5).abs() < f32::EPSILON);
    // Every audio file of every message now plays at 1.5; voice messages keep theirs.
    assert!((model(&app, CLIP).rate - 1.5).abs() < f32::EPSILON);
    assert!((model(&app, VOICE).rate - 1.0).abs() < f32::EPSILON);
    let saved = |effects: &[Effect]| {
        effects.iter().find_map(|effect| match effect {
            Effect::Persist(PersistOp::SaveMachineSettings(settings)) => Some(settings.media_rates),
            _ => None,
        })
    };
    assert_eq!(
        saved(&effects),
        Some(PlaybackRates {
            audio: 1.5,
            voice_message: 1.0,
        })
    );
    let effects = app.apply(play(MESSAGE, CLIP));
    let (clip, ..) = opened(&effects);
    assert!(
        commands(&effects).contains(&MediaCommand::SetRate {
            id: clip,
            rate: 1.5
        }),
        "{effects:?}"
    );
    // A voice message's rate steps through its own list and is saved beside it.
    let effects = app.apply(cycle(VOICE_MESSAGE, VOICE));
    assert_eq!(
        saved(&effects),
        Some(PlaybackRates {
            audio: 1.5,
            voice_message: 1.5,
        })
    );

    // At the next start the saved rates apply.
    let mut settings = LocalSettings::new(Uuid::nil(), "t".repeat(32));
    settings.media_rates = PlaybackRates {
        audio: 2.0,
        voice_message: 0.75,
    };
    let mut app = app_with(settings);
    assert!((model(&app, SONG).rate - 2.0).abs() < f32::EPSILON);
    assert!((model(&app, VOICE).rate - 0.75).abs() < f32::EPSILON);
    let effects = app.apply(play(VOICE_MESSAGE, VOICE));
    let (voice, ..) = opened(&effects);
    assert!(
        commands(&effects).contains(&MediaCommand::SetRate {
            id: voice,
            rate: 0.75
        }),
        "{effects:?}"
    );
    // Stepping on from a saved rate follows the list: 2 is followed by 0.75.
    app.apply(cycle(MESSAGE, SONG));
    assert!((model(&app, SONG).rate - 0.75).abs() < f32::EPSILON);
}

#[test]
fn stop_releases_player() {
    let mut app = app();
    let (id, ..) = opened(&app.apply(play(MESSAGE, SONG)));
    app.apply(opened_event(id, Some(SONG_LENGTH)));
    // #352: stop closes the player (its sound leaves the mixer), not a gain of 0.
    let effects = app.apply(user(UserAction::StopAttachment));
    assert_eq!(commands(&effects), vec![MediaCommand::Close(id)]);
    assert!(
        !effects
            .iter()
            .any(|effect| matches!(effect, Effect::Audio(AudioCommand::SetGain { .. }))),
        "{effects:?}"
    );
    assert!(!model(&app, SONG).playing);
    assert_eq!(model(&app, SONG).position, Duration::ZERO);
    // Late events of the closed player change nothing.
    app.apply(CoreEvent::Media(MediaEvent::Position {
        id,
        position: Duration::from_secs(3),
    }));
    assert_eq!(model(&app, SONG).position, Duration::ZERO);
    assert!(commands(&app.apply(user(UserAction::StopAttachment))).is_empty());

    // The end releases it too.
    let (id, ..) = opened(&app.apply(play(MESSAGE, SONG)));
    let effects = app.apply(CoreEvent::Media(MediaEvent::Ended(id)));
    assert_eq!(commands(&effects), vec![MediaCommand::Close(id)]);
    assert!(!model(&app, SONG).playing);

    // So does a failure.
    let (id, ..) = opened(&app.apply(play(MESSAGE, SONG)));
    let effects = app.apply(CoreEvent::Media(MediaEvent::Failed {
        id,
        error: flaxative_core::chat::VideoError::Network,
    }));
    assert_eq!(commands(&effects), vec![MediaCommand::Close(id)]);
    assert!(!model(&app, SONG).playing);

    // Deleting the message closes it.
    let (id, ..) = opened(&app.apply(play(MESSAGE, SONG)));
    let effects = app.apply(CoreEvent::Gateway(GatewayEvent::MessageDelete {
        id: MESSAGE,
        channel_id: TEXT,
        guild_id: None,
    }));
    assert!(commands(&effects).contains(&MediaCommand::Close(id)));

    // Logging out closes it.
    let mut app = self::app();
    let (id, ..) = opened(&app.apply(play(MESSAGE, SONG)));
    let effects = app.apply(user(UserAction::Logout));
    assert!(
        commands(&effects).contains(&MediaCommand::Close(id)),
        "{effects:?}"
    );
}

/// A press on pause pauses the player and keeps its position; play resumes it there, as the
/// original's play/pause toggle (`useMediaPlayer.ts` `toggle`, #576).
#[test]
fn pause_and_resume_keep_the_position() {
    let mut app = app();
    let (id, ..) = opened(&app.apply(play(MESSAGE, SONG)));
    app.apply(opened_event(id, Some(SONG_LENGTH)));
    app.apply(CoreEvent::Media(MediaEvent::Position {
        id,
        position: Duration::from_secs(42),
    }));
    let effects = app.apply(user(UserAction::PauseAttachment));
    assert_eq!(commands(&effects), vec![MediaCommand::Pause(id)]);
    let paused = model(&app, SONG);
    assert!(paused.playing, "still the attachment of the open player");
    assert!(paused.paused);
    assert_eq!(paused.position, Duration::from_secs(42));
    let playback = flaxative_core::selectors::media_playback(&app).expect("the paused attachment");
    assert!(!playback.playing);
    // Pausing again changes nothing.
    assert!(commands(&app.apply(user(UserAction::PauseAttachment))).is_empty());
    // A seek while paused moves the paused player.
    let effects = app.apply(seek(SONG, 0.5));
    assert_eq!(
        commands(&effects),
        vec![MediaCommand::Seek {
            id,
            to: Duration::from_secs(90),
        }]
    );
    // Play resumes the same player: no new one, no close.
    let effects = app.apply(play(MESSAGE, SONG));
    assert_eq!(commands(&effects), vec![MediaCommand::Play(id)]);
    let resumed = model(&app, SONG);
    assert!(resumed.playing && !resumed.paused);
    assert_eq!(resumed.position, Duration::from_secs(90));
    assert!(
        flaxative_core::selectors::media_playback(&app).is_some_and(|playback| playback.playing)
    );

    // Another attachment closes the paused one.
    app.apply(user(UserAction::PauseAttachment));
    let effects = app.apply(play(MESSAGE, CLIP));
    assert!(commands(&effects).contains(&MediaCommand::Close(id)));
    assert!(!model(&app, SONG).playing && !model(&app, SONG).paused);
    // Nothing playing: pause does nothing.
    app.apply(user(UserAction::StopAttachment));
    assert!(commands(&app.apply(user(UserAction::PauseAttachment))).is_empty());
}

#[test]
fn one_player_at_a_time() {
    let mut app = app();
    let (song, ..) = opened(&app.apply(play(MESSAGE, SONG)));
    let effects = app.apply(play(MESSAGE, CLIP));
    let (clip, url, ..) = opened(&effects);
    assert_ne!(song, clip);
    assert!(url.ends_with("/clip.mp3?proxy"), "{url}");
    let all = commands(&effects);
    assert_eq!(all.first(), Some(&MediaCommand::Close(song)), "{all:?}");
    assert!(!model(&app, SONG).playing);
    assert!(model(&app, CLIP).playing);
    // The first player's end is not the second's.
    assert!(commands(&app.apply(CoreEvent::Media(MediaEvent::Ended(song)))).is_empty());
    assert!(model(&app, CLIP).playing);

    // Volume and mute are the video players' (saved under `[media]`).
    app.apply(opened_event(clip, None));
    let effects = app.apply(user(UserAction::SetMediaVolume(0.5)));
    let gain = 0.5_f32.powf(2.8);
    assert!(
        commands(&effects).iter().any(|command| matches!(
            command,
            MediaCommand::SetGain { id, gain: set } if *id == clip && (set - gain).abs() < 1e-6
        )),
        "{effects:?}"
    );
    assert!((model(&app, CLIP).volume - 0.5).abs() < f32::EPSILON);
    let effects = app.apply(user(UserAction::ToggleMediaMute));
    assert!(commands(&effects).contains(&MediaCommand::SetGain {
        id: clip,
        gain: 0.0
    }));
    assert!(model(&app, CLIP).muted);
    // A new player opens at the saved gain.
    let (_, _, _, gain) = opened(&app.apply(play(MESSAGE, SONG)));
    assert!(gain.abs() < f32::EPSILON);

    // Only audio attachments play this way.
    assert!(commands(&app.apply(play(MESSAGE, VIDEOS[0]))).is_empty());
    assert!(commands(&app.apply(play(Snowflake(42), SONG))).is_empty());
}

#[test]
fn audio_player_counts_against_the_video_limit() {
    let mut app = app();
    for id in VIDEOS.iter().take(MAX_VIDEO_PLAYERS) {
        app.apply(user(UserAction::PlayVideo(VideoTarget::Attachment {
            message_id: MESSAGE,
            attachment_id: *id,
        })));
    }
    assert_eq!(app.chat.video.players.len(), MAX_VIDEO_PLAYERS);
    // The playback runtime opens at most eight players (four videos, four GIFVs): the audio
    // attachment takes a video's place.
    let effects = app.apply(play(MESSAGE, SONG));
    opened(&effects);
    assert_eq!(app.chat.video.players.len(), MAX_VIDEO_PLAYERS - 1);
    assert!(
        commands(&effects)
            .iter()
            .any(|command| matches!(command, MediaCommand::Close(_))),
        "{effects:?}"
    );
    // And a video opened while it plays makes room the same way.
    let effects = app.apply(user(UserAction::PlayVideo(VideoTarget::Attachment {
        message_id: MESSAGE,
        attachment_id: VIDEOS[0],
    })));
    assert!(model(&app, SONG).playing);
    assert!(
        app.chat.video.players.len() < MAX_VIDEO_PLAYERS,
        "{effects:?}"
    );
}
