//! The shared trim waveform (voice messages plan Task 9): the playhead is drawn only while
//! the selection plays. The soundboard and entrance trimmer goldens (`soundboard_trimmer*`)
//! pin that the waveform they draw did not change.

use flaxative_ui::widgets::trim_waveform::{
    PLAYHEAD_ID, PLAYHEAD_WIDTH, TrimMessage, TrimWaveform, trim_waveform,
};

mod headless;
use headless::Harness;

fn model(playhead: Option<f32>) -> TrimWaveform {
    TrimWaveform {
        bars: vec![0.5; 136],
        bar_count: 136,
        start: 0.2,
        end: 0.8,
        playhead,
        width: 408.0,
        height: 96.0,
    }
}

#[test]
fn trim_waveform_draws_the_playhead_only_when_given() {
    let mut harness = Harness::new();
    let none = model(None);
    let mut frame = harness.frame(trim_waveform(&none, |message: TrimMessage| message));
    assert!(harness.containers(&mut frame, PLAYHEAD_ID).is_empty());

    let half = model(Some(0.5));
    let mut frame = harness.frame(trim_waveform(&half, |message: TrimMessage| message));
    let playheads = harness.containers(&mut frame, PLAYHEAD_ID);
    assert_eq!(playheads.len(), 1);
    // Its line is at half the width (the container spans the left padding and the line).
    let right = playheads[0].x + playheads[0].width;
    assert!(
        (right - (204.0 + PLAYHEAD_WIDTH / 2.0)).abs() < 0.5,
        "{playheads:?}"
    );
}

/// Review of #1574: a press holds the pointer until the release, or until the pointer
/// leaves the window or the window loses the focus (a release it never hears).
#[test]
fn a_lost_release_ends_the_drag() {
    use iced::{Event, Point, mouse, window};
    let mut harness = Harness::new();
    let model = model(None);
    for lost in [
        Event::Mouse(mouse::Event::CursorLeft),
        Event::Window(window::Event::Unfocused),
    ] {
        let mut frame = harness.frame(trim_waveform(&model, |message: TrimMessage| message));
        let at = Point::new(100.0, 40.0);
        let pressed = harness.event(
            &mut frame,
            at,
            &Event::Mouse(mouse::Event::ButtonPressed(mouse::Button::Left)),
        );
        assert!(pressed.contains(&TrimMessage::Press), "{pressed:?}");
        // Held, a move outside is still reported, kept to the width.
        let outside = Point::new(700.0, 300.0);
        let moved = harness.event(
            &mut frame,
            outside,
            &Event::Mouse(mouse::Event::CursorMoved { position: outside }),
        );
        assert_eq!(moved, [TrimMessage::Pointer(408.0)]);
        assert_eq!(
            harness.event(&mut frame, outside, &lost),
            [TrimMessage::Release]
        );
        // Then nothing more: the drag is over.
        let elsewhere = Point::new(650.0, 300.0);
        assert!(
            harness
                .event(
                    &mut frame,
                    elsewhere,
                    &Event::Mouse(mouse::Event::CursorMoved {
                        position: elsewhere
                    }),
                )
                .is_empty()
        );
    }
}
