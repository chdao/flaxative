//! Real hardware decoding, on a machine with a GPU only: run with `FLUXER_HW_DECODER_TESTS=1`.
//! CI runs software decoding; these are checked on a desktop.

mod support;

use std::time::Duration;

use flaxative_media_playback::{HwKind, HwPreference, OpenOptions, PlayerEvent, hardware_decoders};
use support::{FakeAudio, fixture, open_bytes, playing, serial};

fn enabled() -> bool {
    std::env::var_os("FLUXER_HW_DECODER_TESTS").is_some_and(|v| v == "1")
}

fn decodes_h264_with(kind: HwKind) {
    if !enabled() {
        eprintln!("skipped: set FLUXER_HW_DECODER_TESTS=1 on a machine with a GPU");
        return;
    }
    let _serial = serial();
    assert!(
        hardware_decoders().contains(&kind),
        "{kind:?} not available: {:?}",
        hardware_decoders()
    );
    let options = OpenOptions {
        hardware: HwPreference::Auto,
        ..playing()
    };
    let mut run = open_bytes(
        fixture("h264_aac_64x64.mp4"),
        options,
        Some(FakeAudio::realtime()),
        None,
    );
    let info = run.opened();
    assert_eq!(info.hardware, Some(kind), "{info:?}");
    let end = run.wait(Duration::from_secs(10), |e| {
        matches!(e, PlayerEvent::Ended | PlayerEvent::Error(_))
    });
    assert_eq!(end, Some(PlayerEvent::Ended), "{:?}", run.seen);
    let frames = run.frames.all();
    assert!(frames.len() >= 5, "{} frames", frames.len());
    assert!(
        frames
            .iter()
            .all(|f| (f.width, f.height) == (64, 64) && f.validate().is_ok())
    );
}

#[cfg(target_os = "linux")]
#[test]
fn vaapi_decodes_h264_fixture() {
    decodes_h264_with(HwKind::Vaapi);
}

#[cfg(windows)]
#[test]
fn d3d11va_decodes_h264_fixture() {
    decodes_h264_with(HwKind::D3d11va);
}
