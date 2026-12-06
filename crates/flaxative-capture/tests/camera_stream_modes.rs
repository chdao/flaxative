//! The stream mode rule over the fake's capture card modes (capture card spec §4.2, §9), at
//! the boxes a stream asks for, and listing and pairing a capture card opening nothing.

use flaxative_capture::camera::fake::{
    FakeCamera, FakeCameraControl, capture_card_1080p30_modes, capture_card_mjpeg_1080p60_modes,
    capture_card_modes, capture_card_usb3_modes, webcam_modes,
};
use flaxative_capture::camera::format::{self, FrameInterval, Mode, PixelLayout, StreamMode};
use flaxative_capture::camera::{CameraCapturer, CameraDevice, CameraTarget, pair};
use flaxative_video::convert::PREFER_UNCOMPRESSED;

use PixelLayout::{Mjpeg, Nv12, Yuyv};

const BOX_720P30: (u32, u32, u32) = (1280, 720, 30);
const BOX_1080P60: (u32, u32, u32) = (1920, 1080, 60);
const BOX_1440P60: (u32, u32, u32) = (2560, 1440, 60);

fn mode(layout: PixelLayout, width: u32, height: u32, fps: u32) -> Mode {
    Mode {
        layout,
        width,
        height,
        interval: FrameInterval::fps(fps),
    }
}

fn target(width: u32, height: u32, fps: u32) -> CameraTarget {
    CameraTarget { width, height, fps }
}

fn stream(modes: &[Mode], (width, height, fps): (u32, u32, u32)) -> StreamMode {
    format::choose_for_stream(modes, width, height, fps).expect("a usable mode")
}

/// The back ends pick the mode with `format::choose` from the target the stream hands them:
/// for every table row, that is the mode the stream chose.
fn assert_back_end_agrees(modes: &[Mode], chosen: StreamMode) {
    let picked = format::choose(modes, chosen.target, PREFER_UNCOMPRESSED).unwrap();
    assert_eq!(picked, chosen.mode, "{chosen:?}");
}

#[test]
fn choose_for_stream_usb2_card() {
    let modes = capture_card_modes();
    let table = [
        (
            BOX_720P30,
            mode(Mjpeg, 1280, 720, 60),
            target(1280, 720, 30),
        ),
        (
            BOX_1080P60,
            mode(Mjpeg, 1920, 1080, 60),
            target(1920, 1080, 60),
        ),
        (
            BOX_1440P60,
            mode(Mjpeg, 1920, 1080, 60),
            target(1920, 1080, 60),
        ),
    ];
    for (stream_box, expected, expected_target) in table {
        let chosen = stream(&modes, stream_box);
        assert_eq!(chosen.mode, expected, "{stream_box:?}");
        assert_eq!(chosen.target, expected_target, "{stream_box:?}");
        assert_back_end_agrees(&modes, chosen);
    }
}

#[test]
fn choose_for_stream_mjpeg_only_1080p60_card() {
    let modes = capture_card_mjpeg_1080p60_modes();
    let table = [
        (
            BOX_720P30,
            mode(Mjpeg, 1280, 720, 60),
            target(1280, 720, 30),
        ),
        (
            BOX_1080P60,
            mode(Mjpeg, 1920, 1080, 60),
            target(1920, 1080, 60),
        ),
        (
            BOX_1440P60,
            mode(Mjpeg, 1920, 1080, 60),
            target(1920, 1080, 60),
        ),
    ];
    for (stream_box, expected, expected_target) in table {
        let chosen = stream(&modes, stream_box);
        assert_eq!(chosen.mode, expected, "{stream_box:?}");
        assert_eq!(chosen.target, expected_target, "{stream_box:?}");
        assert_back_end_agrees(&modes, chosen);
    }
}

#[test]
fn choose_for_stream_usb3_card_prefers_nv12_and_never_4k() {
    let modes = capture_card_usb3_modes();
    let table = [
        (BOX_720P30, mode(Nv12, 1280, 720, 60), target(1280, 720, 30)),
        (
            BOX_1080P60,
            mode(Nv12, 1920, 1080, 60),
            target(1920, 1080, 60),
        ),
        // 1440p60 MJPEG fits the box and reaches the rate: the largest that fits.
        (
            BOX_1440P60,
            mode(Mjpeg, 2560, 1440, 60),
            target(2560, 1440, 60),
        ),
    ];
    for (stream_box, expected, expected_target) in table {
        let chosen = stream(&modes, stream_box);
        assert_eq!(chosen.mode, expected, "{stream_box:?}");
        assert_eq!(chosen.target, expected_target, "{stream_box:?}");
        assert_back_end_agrees(&modes, chosen);
    }
}

#[test]
fn choose_for_stream_1080p30_only_card_runs_at_its_rate() {
    let modes = capture_card_1080p30_modes();
    let table = [
        (BOX_720P30, mode(Yuyv, 1280, 720, 30), target(1280, 720, 30)),
        (
            BOX_1080P60,
            mode(Mjpeg, 1920, 1080, 30),
            target(1920, 1080, 30),
        ),
        (
            BOX_1440P60,
            mode(Mjpeg, 1920, 1080, 30),
            target(1920, 1080, 30),
        ),
    ];
    for (stream_box, expected, expected_target) in table {
        let chosen = stream(&modes, stream_box);
        assert_eq!(chosen.mode, expected, "{stream_box:?}");
        assert_eq!(chosen.target, expected_target, "{stream_box:?}");
        assert_back_end_agrees(&modes, chosen);
    }
}

#[test]
fn choose_for_stream_webcam_modes() {
    // A webcam in the Devices list (spec §12 Q7): its best 30 FPS mode inside the box.
    let modes = webcam_modes();
    for (stream_box, expected, expected_target) in [
        (
            BOX_720P30,
            mode(Mjpeg, 1280, 720, 30),
            target(1280, 720, 30),
        ),
        (
            BOX_1080P60,
            mode(Mjpeg, 1920, 1080, 30),
            target(1920, 1080, 30),
        ),
        (
            BOX_1440P60,
            mode(Mjpeg, 1920, 1080, 30),
            target(1920, 1080, 30),
        ),
    ] {
        let chosen = stream(&modes, stream_box);
        assert_eq!(chosen.mode, expected, "{stream_box:?}");
        assert_eq!(chosen.target, expected_target, "{stream_box:?}");
        assert_back_end_agrees(&modes, chosen);
    }
}

#[test]
fn choose_for_stream_spec_rows() {
    // Spec §4.2, "No matching mode", row by row.
    // Nothing at the stream's rate: the fastest mode, at the device's rate.
    let only_30 = [mode(Mjpeg, 1920, 1080, 30)];
    let chosen = stream(&only_30, BOX_1440P60);
    assert_eq!(chosen.target, target(1920, 1080, 30));
    // Only modes larger than the box: the smallest, scaled into the box.
    let only_4k = [mode(Mjpeg, 3840, 2160, 60), mode(Mjpeg, 4096, 2160, 30)];
    let chosen = stream(&only_4k, BOX_720P30);
    assert_eq!(chosen.mode, mode(Mjpeg, 3840, 2160, 60));
    assert_eq!(chosen.target, target(1280, 720, 30));
    // Only modes smaller than the box: the largest, at its own size.
    let small = [mode(Yuyv, 640, 480, 60), mode(Yuyv, 1280, 720, 60)];
    let chosen = stream(&small, BOX_1440P60);
    assert_eq!(chosen.target, target(1280, 720, 60));
    // No usable mode: none, and the share does not start.
    let h264 = PixelLayout::from_fourcc(u32::from_le_bytes(*b"H264"));
    assert_eq!(
        format::choose_for_stream(&[mode(h264, 1920, 1080, 60)], 1920, 1080, 60),
        None
    );
}

#[test]
fn listing_and_pairing_open_nothing() {
    let control = FakeCameraControl::new();
    control.plug_with_modes(
        CameraDevice {
            id: "fake:card".into(),
            name: "USB3.0 Video".into(),
        },
        capture_card_modes(),
    );
    let mut camera = FakeCamera::new(control.clone());
    let devices = camera.list().unwrap();
    assert_eq!(devices.len(), 3);
    let inputs = vec![
        ("fake:mic".to_string(), "Microphone".to_string()),
        (
            "fake:card-audio".to_string(),
            "Digital Audio Interface (USB3.0 Video)".to_string(),
        ),
    ];
    for device in &devices {
        let _ = pair::paired_input(device, &inputs);
        let _ = pair::pair_by_name(device, &inputs);
        let _ = pair::pair_by_udev_string(&device.id, &inputs);
    }
    assert_eq!(control.opened(), 0);
    assert_eq!(control.open_now(), 0);
}
