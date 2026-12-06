//! The voice message player's bars (#635, voice messages plan Task 13, spec §5.8): the
//! original's `decodeWaveform`, `resampleWaveform`, played bars, bar heights; the card's
//! rates, time left and seek by bar; any other audio keeps the ordinary card. The scenes
//! `voice_message_player*` and `voice_message_failed` are drawn on lavapipe.

use std::time::Duration;

use flaxative_ui::widgets::message_content::attachments::Message as AttachmentMessage;
use flaxative_ui::widgets::message_content::audio::{self, Message};
use flaxative_ui::widgets::message_content::voice_message::{
    BAR_COUNT, bar_height, decode_waveform, played_bars, resample, seek_fraction,
};
use fluxer_proto::Snowflake;

#[test]
fn decode_matches_atob() {
    assert_eq!(decode_waveform("AH//"), [0.0, 127.0 / 255.0, 1.0]);
    assert!(decode_waveform("not base64!").is_empty());
    assert!(decode_waveform("").is_empty());
    let huge = "A".repeat(1 << 20);
    assert!(
        decode_waveform(&huge).is_empty(),
        "1 MB: flat bars, no panic"
    );
}

#[test]
fn resample_matches_the_original() {
    let equal: Vec<f32> = (0..32).map(|i| i as f32 / 31.0).collect();
    assert_eq!(resample(&equal, 32), equal);
    let short = [0.5, 1.0];
    let padded = resample(&short, 32);
    assert_eq!(padded.len(), 32);
    assert_eq!(&padded[..2], &short);
    assert!(padded[2..].iter().all(|&v| v == 0.0));
    // 256 → 32: runs of 8 by the original's Math.round boundaries, means of a ramp.
    let ramp: Vec<f32> = (0..256).map(|i| i as f32).collect();
    let bars = resample(&ramp, 32);
    assert_eq!(bars.len(), 32);
    for (n, bar) in bars.iter().enumerate() {
        let expected = (8 * n) as f32 + 3.5;
        assert!((bar - expected).abs() < 1e-3, "{n}: {bar}");
    }
    // An uneven ratio: 100 → 32 (boundaries round(3.125 × k)).
    let ramp: Vec<f32> = (0..100).map(|i| i as f32).collect();
    let bars = resample(&ramp, 32);
    assert_eq!(bars[0], 1.0, "0..3");
    assert_eq!(bars[1], 4.0, "3..6");
}

#[test]
fn played_bars_rounds() {
    assert_eq!(played_bars(0.0, BAR_COUNT), 0);
    assert_eq!(played_bars(0.5, BAR_COUNT), 16);
    assert_eq!(played_bars(0.49, BAR_COUNT), 16);
    assert_eq!(played_bars(0.48, BAR_COUNT), 15);
    assert_eq!(played_bars(2.0, BAR_COUNT), 32);
    assert_eq!(played_bars(f32::NAN, BAR_COUNT), 0);
}

#[test]
fn bar_height_range() {
    assert!((bar_height(0.0) - 2.0 / 24.0).abs() < 1e-6);
    assert!((bar_height(1.0) - 1.0).abs() < 1e-6);
    assert!((bar_height(9.0) - 1.0).abs() < 1e-6);
}

fn voice_card(position: Duration) -> audio::Model {
    audio::Model {
        message_id: Snowflake(1),
        attachment_id: Snowflake(2),
        name: "voice-message-1764806400000".to_owned(),
        extension: ".m4a".to_owned(),
        size: "48.2kB".to_owned(),
        duration: "0:04".to_owned(),
        active: true,
        playing: true,
        hidden: false,
        expired: false,
        download: None,
        position,
        length: Some(Duration::from_secs(4)),
        rate: 1.0,
        volume: 1.0,
        muted: false,
        favorite: None,
        voice: Some(vec![0.5; BAR_COUNT]),
    }
}

#[test]
fn player_has_rates_and_remaining_time() {
    assert_eq!(
        flaxative_core::chat::media::VOICE_PLAYBACK_RATES,
        [0.75, 1.0, 1.5, 2.0]
    );
    let card = voice_card(Duration::from_millis(1_500));
    assert_eq!(card.remaining_text(), "0:02");
    assert_eq!(voice_card(Duration::ZERO).remaining_text(), "0:04");
}

#[test]
fn click_on_bar_seeks() {
    assert_eq!(seek_fraction(16, 32), 0.5);
    assert_eq!(seek_fraction(0, 32), 0.0);
    // The bars are pressable: a press over them seeks to the bar's share.
    let card = voice_card(Duration::ZERO);
    let mut harness = headless::Harness::new();
    let clicks = harness.click_each(
        || audio::view(&card, None),
        headless::grid((0u16..400).step_by(2), (0u16..140).step_by(2)),
        iced::mouse::Button::Left,
    );
    let fractions: Vec<f32> = clicks
        .into_iter()
        .flat_map(|(_, published)| published)
        .filter_map(|message| match message {
            AttachmentMessage::Audio(Message::Seek { fraction, .. }) => Some(fraction),
            _ => None,
        })
        .collect();
    assert!(
        fractions.contains(&0.5),
        "bar 16 seeks to half: {fractions:?}"
    );
}

#[test]
fn ordinary_audio_keeps_the_card() {
    let mut card = voice_card(Duration::ZERO);
    card.voice = None;
    // Drawn without bars; nothing panics either way.
    let mut harness = headless::Harness::new();
    let _ = harness.frame(audio::view(&card, None));
    let _ = harness.frame(audio::view(&voice_card(Duration::ZERO), None));
}

mod headless;
