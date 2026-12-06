//! The voice message modal and its entry points (voice messages plan Task 11, spec §5.2,
//! §5.3): the plus menu row, the texts of each stage, the timer, the handles, the live
//! waveform's sizes, the playhead, Cancel and the error modal. The scenes
//! `plus_menu_voice_message*` and `voice_message_modal_*` are drawn on lavapipe.

use std::time::{Duration, Instant};

use flaxative_core::UserAction;
use flaxative_core::chat::voice_note::{Failure, RATE, ReviewError, VoiceNoteAction};
use flaxative_core::selectors::voice_note::VoiceModalModel;
use flaxative_ui::screens::main::composer::{CANNOT_SEND, PlusItem, plus_menu};
use flaxative_ui::screens::main::voice_note::{
    self, Message, State, format_elapsed, live_bar_height, seconds2,
};

mod headless;
use headless::Harness;

fn texts(model: &VoiceModalModel) -> Vec<String> {
    let mut harness = Harness::new();
    let mut frame = harness.frame(voice_note::view(model, None));
    harness.texts(&mut frame)
}

fn reviewing(start_ms: u64, end_ms: u64) -> VoiceModalModel {
    reviewing_with(start_ms, end_ms, false, None, true, None)
}

fn reviewing_with(
    start_ms: u64,
    end_ms: u64,
    playing: bool,
    error: Option<ReviewError>,
    can_send: bool,
    send_blocked: Option<u32>,
) -> VoiceModalModel {
    VoiceModalModel::Reviewing {
        total_ms: 4_000,
        peaks: vec![0.5; 600],
        start_ms,
        end_ms,
        playing,
        error,
        can_send,
        send_blocked,
    }
}

#[test]
fn plus_menu_items_and_hints() {
    // Allowed: after "Upload your message as a file", enabled, the keybind as its hint.
    let items = plus_menu::items(true, true, true, false);
    assert_eq!(
        items,
        [
            PlusItem::UploadFile,
            PlusItem::UploadAsFile,
            PlusItem::SendVoiceMessage
        ]
    );
    assert_eq!(PlusItem::SendVoiceMessage.label(), "Send voice message");
    assert_eq!(
        plus_menu::hint(PlusItem::SendVoiceMessage, true, true),
        Some("Ctrl+Alt+V")
    );
    assert!(!plus_menu::disabled(PlusItem::SendVoiceMessage, true, true));
    // No SEND_MESSAGES: disabled with the composer's text.
    assert!(plus_menu::disabled(PlusItem::SendVoiceMessage, false, true));
    assert_eq!(
        plus_menu::hint(PlusItem::SendVoiceMessage, false, true),
        Some(CANNOT_SEND)
    );
    // No ATTACH_FILES.
    assert!(plus_menu::disabled(PlusItem::SendVoiceMessage, true, false));
    assert_eq!(
        plus_menu::hint(PlusItem::SendVoiceMessage, true, false),
        Some("You can't upload files in this channel.")
    );
    assert_eq!(
        plus_menu::items(true, false, false, false),
        [PlusItem::SendVoiceMessage]
    );
    // A draft: not offered.
    assert_eq!(
        plus_menu::items(true, true, false, true),
        [PlusItem::UploadFile]
    );
}

#[test]
fn modal_texts_per_stage() {
    let recording = texts(&VoiceModalModel::Recording {
        elapsed_ms: 12_345,
        amplitudes: vec![0.5; 10],
    });
    for expected in [
        "Voice message",
        "Recording",
        "0:12.3",
        "Speak now. Press Stop when you are done — you can trim afterwards.",
        "Cancel",
        "Stop",
    ] {
        assert!(
            recording.iter().any(|t| t == expected),
            "{expected}: {recording:?}"
        );
    }
    let starting = texts(&VoiceModalModel::Starting);
    assert!(starting.iter().any(|t| t == "Recording"), "{starting:?}");

    let review = texts(&reviewing(0, 1_230));
    for expected in [
        "Selection: 1.23s",
        "0.00s → 1.23s",
        "Play",
        "Re-record",
        "Cancel",
        "Send",
        "Drag the handles to trim, then press Send.",
    ] {
        assert!(
            review.iter().any(|t| t == expected),
            "{expected}: {review:?}"
        );
    }
    let playing = texts(&reviewing_with(0, 1_230, true, None, true, None));
    assert!(playing.iter().any(|t| t == "Pause"));

    let denied = texts(&VoiceModalModel::PermissionError);
    assert!(
        denied.iter().any(|t| t
            == "Microphone access was denied. Enable it in your system settings and try again.")
    );
    assert!(denied.iter().any(|t| t == "Start recording"));
}

#[test]
fn format_elapsed_is_the_originals() {
    assert_eq!(format_elapsed(12_345), "0:12.3");
    assert_eq!(format_elapsed(61_000), "1:01.0");
    assert_eq!(seconds2(1_230), "1.23s");
}

#[test]
fn handles_are_keyboard_sliders() {
    assert_eq!(voice_note::SELECTION_START, "Selection start");
    assert_eq!(voice_note::SELECTION_END, "Selection end");
    let model = reviewing(1_000, 3_000);
    let mut state = State::default();
    let set = |actions: Vec<UserAction>| match actions.as_slice() {
        [UserAction::VoiceNote(VoiceNoteAction::SetSelection { start, end })] => (*start, *end),
        other => panic!("{other:?}"),
    };
    // Right on the end: +0.1 s; left on the start: −0.1 s.
    assert_eq!(
        set(voice_note::update(
            &mut state,
            Message::Nudge {
                end: true,
                steps: 1
            },
            &model
        )),
        (RATE, 3_100 * RATE / 1000)
    );
    assert_eq!(
        set(voice_note::update(
            &mut state,
            Message::Nudge {
                end: false,
                steps: -1
            },
            &model
        )),
        (900 * RATE / 1000, 3 * RATE)
    );
    // Clamped: the end not past the recording, the start not below 0.
    assert_eq!(
        set(voice_note::update(
            &mut state,
            Message::Nudge {
                end: true,
                steps: 100
            },
            &model
        ))
        .1,
        4 * RATE
    );
    assert_eq!(
        set(voice_note::update(
            &mut state,
            Message::Nudge {
                end: false,
                steps: -100
            },
            &model
        ))
        .0,
        0
    );
}

/// The waveform's arrow keys on a focused handle (#1574) are the modal's nudges.
#[test]
fn waveform_keys_nudge_the_handles() {
    let model = reviewing(1_000, 3_000);
    let mut state = State::default();
    let actions = voice_note::update(
        &mut state,
        Message::Waveform(flaxative_ui::widgets::trim_waveform::TrimMessage::Nudge {
            end: true,
            steps: -1,
        }),
        &model,
    );
    assert!(
        matches!(
            actions.as_slice(),
            [UserAction::VoiceNote(VoiceNoteAction::SetSelection { start, end })]
                if *start == RATE && *end == 2_900 * RATE / 1000
        ),
        "{actions:?}"
    );
}

#[test]
fn send_disabled_too_short_and_slowmode() {
    let short = reviewing_with(0, 300, false, Some(ReviewError::TooShort), false, None);
    let found = texts(&short);
    assert!(
        found
            .iter()
            .any(|t| t == "Selection must be at least 0.5s."),
        "{found:?}"
    );
    let slow = reviewing_with(0, 2_000, false, None, false, Some(42));
    let found = texts(&slow);
    let countdown = format!(
        "Slowmode is active ({})",
        flaxative_ui::screens::main::composer::status_rail::format_time(42)
    );
    assert!(found.contains(&countdown), "{found:?}");
}

#[test]
fn live_waveform_geometry() {
    assert_eq!(voice_note::LIVE_BAR_WIDTH, 3.0);
    assert_eq!(voice_note::LIVE_BAR_GAP, 2.0);
    assert_eq!(voice_note::LIVE_HEIGHT, 96.0);
    assert_eq!(voice_note::RECENT_BARS, 8);
    assert_eq!(live_bar_height(0.0), 3.0);
    assert!((live_bar_height(1.0) - 0.85 * 96.0).abs() < 1e-4);
    assert!((live_bar_height(0.5) - 0.5 * 0.85 * 96.0).abs() < 1e-4);
}

#[test]
fn playhead_advances_from_the_preview_start() {
    let mut state = State::default();
    let model = reviewing(1_000, 3_000);
    let now = Instant::now();
    assert_eq!(state.playhead(&model, now), None, "not playing");
    state.toggled(Some(&model), now);
    let playing = reviewing_with(1_000, 3_000, true, None, true, None);
    let at = |d: u64| {
        state
            .playhead(&playing, now + Duration::from_millis(d))
            .unwrap()
    };
    assert!(
        (at(0) - 0.25).abs() < 1e-4,
        "starts at the selection's start"
    );
    assert!((at(1_000) - 0.5).abs() < 1e-4);
    assert!(
        (at(9_000) - 0.75).abs() < 1e-4,
        "stops at the selection's end"
    );
    // Pause.
    state.toggled(Some(&playing), now);
    assert_eq!(state.playhead(&playing, now), None);
}

#[test]
fn escape_and_close_cancel() {
    let mut state = State::default();
    let model = reviewing(0, 2_000);
    assert!(matches!(
        voice_note::update(&mut state, Message::Cancel, &model).as_slice(),
        [UserAction::VoiceNote(VoiceNoteAction::CloseModal)]
    ));
    assert!(matches!(
        voice_note::update(&mut state, Message::Send, &model).as_slice(),
        [UserAction::VoiceNote(VoiceNoteAction::Send)]
    ));
}

#[test]
fn error_modal_texts() {
    for (failure, body) in [
        (
            Failure::SendFailed,
            "Unable to send voice message. Try again.",
        ),
        (Failure::NothingCaptured, "Recording failed. Try again."),
    ] {
        let mut harness = Harness::new();
        let base: flaxative_ui::Element<'_, Message> = iced::widget::text("screen").into();
        let mut frame = harness.frame(voice_note::failure_over(
            base,
            failure,
            Message::DismissFailure,
        ));
        let found = harness.texts(&mut frame);
        assert!(
            found.iter().any(|t| t == "Something went wrong"),
            "{found:?}"
        );
        assert!(found.iter().any(|t| t == body), "{found:?}");
    }
}
