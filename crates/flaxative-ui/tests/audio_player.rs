//! The audio player of an audio attachment (Daily use 37a, spec §3.9, #378;
//! `InlineAudioPlayer.tsx`): `size · M:SS`, the progress and `M:SS / M:SS` from the store's
//! player (Daily use 25), a press or drag on the bar seeking, ← and → seeking 5 %, the rate
//! button cycling `[1, 1.5, 2, 0.75]` with "Playback speed: 1.5x", the shared volume and mute.

use std::collections::HashSet;
use std::time::Duration;

use flaxative_core::chat::MediaEvent;
use flaxative_core::{App, CoreEvent, UserAction};
use flaxative_ui::screens::main::{self as main, messages};
use flaxative_ui::widgets::message_content::attachments::{self, Ctx, Item};
use flaxative_ui::widgets::message_content::{MediaPolicy, audio};
use fluxer_proto::{Message, Snowflake};
use iced::keyboard::key::Code;
use serde_json::json;

mod common;
use common::{ADA, GENERAL, app_with_history};

/// `UserAction` has no `PartialEq`: compares what `Debug` prints.
macro_rules! assert_actions {
    ($left:expr, $right:expr $(,)?) => {
        assert_eq!(format!("{:?}", $left), format!("{:?}", $right))
    };
}

const MESSAGE: Snowflake = Snowflake(1_554_249_000_000_000_701);
const SONG: Snowflake = Snowflake(1_554_249_000_000_000_702);

fn song_message() -> Message {
    let mut message = common::message(MESSAGE.0, ADA, "2026-11-11T13:00:00Z", "");
    message.attachments = serde_json::from_value(json!([{
        "id": SONG.to_string(),
        "filename": "song.ogg",
        "content_type": "audio/ogg",
        "size": 3_040_000,
        "duration": 180.0,
        "url": format!("https://fluxer.forked.io/media/attachments/{GENERAL}/{SONG}/song.ogg"),
        "proxy_url": format!("https://fluxer.forked.io/media/attachments/{GENERAL}/{SONG}/song.ogg"),
    }]))
    .expect("attachments");
    message
}

fn card(app: &App) -> audio::Model {
    let revealed = HashSet::new();
    let ctx = Ctx {
        revealed: &revealed,
        now_unix: 0,
        policy: MediaPolicy::default(),
    };
    let message = &app.messages.by_channel[&GENERAL].items[&MESSAGE].message;
    match attachments::model(app, message, &ctx).items.as_slice() {
        [Item::Audio(card)] => card.clone(),
        other => panic!("one audio card, got {other:?}"),
    }
}

fn apply(app: &mut App, actions: Vec<UserAction>) {
    for action in actions {
        let _ = app.apply(CoreEvent::User(action));
    }
}

/// Playing at 45 s of 3 minutes: a quarter of the bar, "0:45 / 3:00"; → seeks to 30 %, ← to
/// 20 %, never below 0; a drag seeks where it is let go; the rate button cycles 1 → 1.5 → 2
/// → 0.75 → 1 with its tooltip; the volume slider and mute are the media volume's.
#[test]
fn audio_seek_and_rate() {
    let mut app = app_with_history(vec![song_message()]);
    let idle = card(&app);
    assert_eq!(idle.meta(), "2.9MB · 3:00");
    assert_eq!(idle.time_text(), "0:00 / 3:00");
    assert_eq!(idle.progress(), 0.0);
    assert_eq!(idle.rate_text(), "1x");
    assert_eq!(idle.rate_tooltip(), "Playback speed: 1x");
    assert_eq!(idle.press(), audio::Message::Play(SONG));
    // ← at the start stays at 0.
    assert_eq!(
        idle.key(Code::ArrowLeft),
        Some(audio::Message::Seek {
            attachment_id: SONG,
            fraction: 0.0
        })
    );

    // Play it; the player opens and reports 45 s.
    let mut state = messages::State::default();
    state.sync(&app);
    let play = messages::update(
        &mut state,
        messages::Message::Attachment {
            message: MESSAGE,
            event: attachments::Message::Audio(idle.press()),
        },
        &app,
    );
    apply(&mut app, play);
    let player = app.chat.media.playing.as_ref().expect("playing").player;
    let _ = app.apply(CoreEvent::Media(MediaEvent::Opened {
        id: player,
        duration: Some(Duration::from_secs(180)),
        width: 0,
        height: 0,
        has_audio: true,
    }));
    let _ = app.apply(CoreEvent::Media(MediaEvent::Position {
        id: player,
        position: Duration::from_secs(45),
    }));
    let playing = card(&app);
    assert!(playing.active);
    assert_eq!(playing.press(), audio::Message::Pause);
    assert!((playing.progress() - 0.25).abs() < 1e-6);
    assert_eq!(playing.time_text(), "0:45 / 3:00");

    // ← and → with the pointer on the card: ±5 % of the length.
    let mut local = flaxative_ui::Local::default();
    local.account.messages.sync(&app);
    let hover = main::update(
        &mut local,
        main::Message::Messages(messages::Message::Attachment {
            message: MESSAGE,
            event: attachments::Message::Audio(audio::Message::Hover {
                attachment_id: SONG,
                entered: true,
            }),
        }),
        &app,
    );
    assert!(hover.is_empty());
    let right = local
        .media
        .audio
        .key(&app, Code::ArrowRight)
        .expect("→ seeks");
    match right {
        UserAction::SeekAttachment {
            message_id,
            attachment_id,
            fraction,
        } => {
            assert_eq!((message_id, attachment_id), (MESSAGE, SONG));
            assert!((fraction - 0.30).abs() < 1e-6, "{fraction}");
        }
        other => panic!("a seek, got {other:?}"),
    }
    let Some(UserAction::SeekAttachment { fraction, .. }) =
        local.media.audio.key(&app, Code::ArrowLeft)
    else {
        panic!("← seeks");
    };
    assert!((fraction - 0.20).abs() < 1e-6, "{fraction}");
    assert!(local.media.audio.key(&app, Code::KeyA).is_none());

    // A drag on the bar shows where it is and seeks where it is let go.
    let drag = |local: &mut flaxative_ui::Local, event| {
        main::update(
            local,
            main::Message::Messages(messages::Message::Attachment {
                message: MESSAGE,
                event: attachments::Message::Audio(event),
            }),
            &app,
        )
    };
    assert!(
        drag(
            &mut local,
            audio::Message::SeekDraft {
                attachment_id: SONG,
                fraction: 0.5
            }
        )
        .is_empty()
    );
    assert_eq!(local.media.audio.shown(&playing).time_text(), "1:30 / 3:00");
    assert_actions!(
        drag(&mut local, audio::Message::SeekRelease),
        [UserAction::SeekAttachment {
            message_id: MESSAGE,
            attachment_id: SONG,
            fraction: 0.5,
        }]
    );
    // The volume slider: dragged, then saved when let go; the mute button.
    assert!(drag(&mut local, audio::Message::VolumeDraft(0.4)).is_empty());
    assert_eq!(local.media.audio.shown(&playing).volume, 0.4);
    assert_actions!(
        drag(&mut local, audio::Message::VolumeRelease),
        [UserAction::SetMediaVolume(0.4)]
    );
    assert_actions!(
        messages::update(
            &mut state,
            messages::Message::Attachment {
                message: MESSAGE,
                event: attachments::Message::Audio(audio::Message::ToggleMute),
            },
            &app,
        ),
        [UserAction::ToggleMediaMute]
    );

    // The rate button: 1 → 1.5 → 2 → 0.75 → 1.
    let mut shown = Vec::new();
    for _ in 0..4 {
        let cycle = messages::update(
            &mut state,
            messages::Message::Attachment {
                message: MESSAGE,
                event: attachments::Message::Audio(audio::Message::CycleRate(SONG)),
            },
            &app,
        );
        apply(&mut app, cycle);
        let card = card(&app);
        shown.push((card.rate_text(), card.rate_tooltip()));
    }
    assert_eq!(
        shown,
        [
            ("1.5x".to_owned(), "Playback speed: 1.5x".to_owned()),
            ("2x".to_owned(), "Playback speed: 2x".to_owned()),
            ("0.75x".to_owned(), "Playback speed: 0.75x".to_owned()),
            ("1x".to_owned(), "Playback speed: 1x".to_owned()),
        ]
    );

    // An hour-long file reads H:MM:SS.
    assert_eq!(audio::format_duration(Some(3_725.0)), "1:02:05");
}
