//! Camera mode selection (`camera::format`, Camera spec §7.3), the fit to the target (never a
//! crop) and the decoding of a delivered buffer (`camera::decode`, §7.4). Pure: no device.

use fluxer_capture::camera::decode;
use fluxer_capture::camera::format::{self, FrameInterval, Mode, PixelLayout};
use fluxer_capture::camera::{CameraError, CameraTarget, forbidden, forbidden_by};
use fluxer_video::pattern::{TestPattern, is_mirrored, read_counter};
use fluxer_video::{FrameData, PixelFormat, VideoFrame};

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

use PixelLayout::{Mjpeg, Nv12, Yuyv};

/// A typical webcam: 4:3 and 16:9 sizes, uncompressed at low rates for the big sizes.
fn webcam() -> Vec<Mode> {
    vec![
        mode(Yuyv, 640, 480, 30),
        mode(Yuyv, 960, 540, 30),
        mode(Yuyv, 1280, 960, 30),
        mode(Yuyv, 1280, 720, 10),
        mode(Yuyv, 1920, 1080, 5),
        mode(Mjpeg, 640, 480, 30),
        mode(Mjpeg, 1280, 720, 30),
        mode(Mjpeg, 1280, 960, 30),
        mode(Mjpeg, 1920, 1080, 30),
    ]
}

#[test]
fn covers_target_prefers_16_9() {
    // 960×540 is too small for 1280×720; 1280×960 covers it but is 4:3; 1280×720 at 30
    // exists only as MJPEG, and that is the smallest 16:9 mode that covers at the rate.
    let chosen = format::choose(&webcam(), target(1280, 720, 30), false).expect("a mode");
    assert_eq!(chosen, mode(Mjpeg, 1280, 720, 30));
    // A 4:3 camera only: the smallest 4:3 mode that covers.
    let four_three = [mode(Yuyv, 640, 480, 30), mode(Yuyv, 1280, 960, 30)];
    assert_eq!(
        format::choose(&four_three, target(1280, 720, 30), false),
        Some(mode(Yuyv, 1280, 960, 30))
    );
}

#[test]
fn uncompressed_wins_when_it_has_the_mode() {
    let chosen = format::choose(&webcam(), target(640, 360, 30), false).expect("a mode");
    // 960×540 is the smallest 16:9 cover; YUYV has it at 30.
    assert_eq!(chosen, mode(Yuyv, 960, 540, 30));
    let both = [mode(Mjpeg, 640, 480, 30), mode(Nv12, 640, 480, 30)];
    assert_eq!(
        format::choose(&both, target(640, 480, 30), false),
        Some(mode(Nv12, 640, 480, 30))
    );
}

#[test]
fn mjpeg_when_only_it_reaches_the_rate() {
    let chosen = format::choose(&webcam(), target(1920, 1080, 30), false).expect("a mode");
    assert_eq!(chosen, mode(Mjpeg, 1920, 1080, 30));
    // Preferring uncompressed (spec §7.4's fallback while MJPEG is too slow) takes YUYV at a
    // lower rate.
    let chosen = format::choose(&webcam(), target(1920, 1080, 30), true).expect("a mode");
    assert_eq!(chosen, mode(Yuyv, 1920, 1080, 5));
    // 29.97 counts as 30.
    let ntsc = [Mode {
        layout: Yuyv,
        width: 1280,
        height: 720,
        interval: FrameInterval {
            numerator: 1001,
            denominator: 30000,
        },
    }];
    assert_eq!(
        format::choose(&ntsc, target(1280, 720, 30), false),
        Some(ntsc[0])
    );
}

#[test]
fn nothing_covers_takes_largest() {
    // Larger than any mode: the largest 16:9 mode, at the rate where it reaches it.
    let chosen = format::choose(&webcam(), target(2560, 1440, 30), false).expect("a mode");
    assert_eq!(chosen, mode(Mjpeg, 1920, 1080, 30));
    // No 16:9 mode at all: the largest.
    let four_three = [mode(Yuyv, 640, 480, 30), mode(Yuyv, 1280, 960, 15)];
    assert_eq!(
        format::choose(&four_three, target(1920, 1080, 30), false),
        Some(mode(Yuyv, 1280, 960, 15))
    );
}

#[test]
fn no_usable_format_is_none() {
    assert_eq!(format::choose(&[], target(1280, 720, 30), false), None);
    let unknown = [
        mode(
            PixelLayout::Other(u32::from_le_bytes(*b"H264")),
            1280,
            720,
            30,
        ),
        // A mode the driver reports with a zero size or interval is not usable.
        mode(Yuyv, 0, 720, 30),
        Mode {
            layout: Yuyv,
            width: 640,
            height: 480,
            interval: FrameInterval {
                numerator: 1,
                denominator: 0,
            },
        },
    ];
    assert_eq!(format::choose(&unknown, target(1280, 720, 30), false), None);
}

#[test]
fn any_offered_mode_is_selectable_by_its_own_target() {
    // Capture cards (owner decision of 2026-11-19): whatever size, aspect and rate a device
    // offers, a target equal to that mode selects it.
    let card = [
        mode(Yuyv, 720, 576, 25),
        mode(Yuyv, 1920, 1080, 60),
        mode(Nv12, 1024, 768, 60),
        mode(Mjpeg, 3840, 2160, 30),
        mode(Yuyv, 2560, 1080, 30),
    ];
    for wanted in card {
        let fps = wanted.interval.denominator / wanted.interval.numerator;
        assert_eq!(
            format::choose(&card, target(wanted.width, wanted.height, fps), false),
            Some(wanted),
            "{wanted:?}"
        );
    }
}

#[test]
fn fit_scales_and_never_crops_4_3() {
    let frame = TestPattern::camera(1280, 960).frame(7);
    let fitted = format::fit(&frame, target(1280, 720, 30));
    assert_eq!((fitted.width, fitted.height), (960, 720));
    assert_eq!(fitted.format(), PixelFormat::I420);
    assert_eq!(read_counter(&fitted), Some(7));
    assert_eq!(is_mirrored(&fitted), Some(false), "capture never mirrors");
    // A frame that already fits is returned as it is.
    let small = TestPattern::camera(640, 480).frame(1);
    assert_eq!(format::fit(&small, target(1280, 720, 30)), small);
    assert_eq!(
        format::fitted_size(1920, 1080, target(1280, 720, 30)),
        (1280, 720)
    );
    assert_eq!(
        format::fitted_size(640, 480, target(1280, 720, 30)),
        (640, 480)
    );
}

/// The Y, U and V planes of a tightly packed I420 frame.
fn planes(frame: &VideoFrame) -> (Vec<u8>, Vec<u8>, Vec<u8>) {
    let FrameData::I420 { y, u, v, strides } = &frame.data else {
        panic!("not I420");
    };
    assert_eq!(strides[0], frame.width);
    (y.to_vec(), u.to_vec(), v.to_vec())
}

#[test]
fn decode_yuyv_uyvy_nv12_and_i420_to_the_same_frame() {
    let (w, h) = (4u32, 2u32);
    // Y = 16, 32, 48, … ; U = 100, 110 ; V = 200, 210 (the same on both rows).
    let y: Vec<u8> = (0..8).map(|i| 16 + 16 * i).collect();
    let yuyv: Vec<u8> = (0..2)
        .flat_map(|row| {
            let y = &y;
            (0..2).flat_map(move |pair| {
                let i = row * 4 + pair * 2;
                [y[i], 100 + 10 * pair as u8, y[i + 1], 200 + 10 * pair as u8]
            })
        })
        .collect();
    let uyvy: Vec<u8> = yuyv
        .as_chunks::<2>()
        .0
        .iter()
        .flat_map(|&[a, b]| [b, a])
        .collect();
    let mut nv12 = y.clone();
    nv12.extend_from_slice(&[100, 200, 110, 210]);
    let mut i420 = y.clone();
    i420.extend_from_slice(&[100, 110, 200, 210]);
    let want = (y.clone(), vec![100, 110], vec![200, 210]);
    for (layout, data, stride) in [
        (PixelLayout::Yuyv, &yuyv, w * 2),
        (PixelLayout::Uyvy, &uyvy, w * 2),
        (PixelLayout::Nv12, &nv12, w),
        (PixelLayout::I420, &i420, w),
    ] {
        let frame = decode::to_i420(layout, w, h, stride, data, 42).expect("decodes");
        assert_eq!((frame.width, frame.height, frame.timestamp_us), (w, h, 42));
        assert_eq!(planes(&frame), want, "{layout:?}");
    }
}

#[test]
fn decode_honours_the_stride() {
    // NV12 4×2 with rows padded to 8 bytes.
    let mut nv12 = vec![0u8; 8 * 3];
    for row in 0..2 {
        for x in 0..4 {
            nv12[row * 8 + x] = 50 + (row * 4 + x) as u8;
        }
    }
    nv12[16..20].copy_from_slice(&[1, 2, 3, 4]);
    let frame = decode::to_i420(PixelLayout::Nv12, 4, 2, 8, &nv12, 0).expect("decodes");
    let (y, u, v) = planes(&frame);
    assert_eq!(y, (50..58).collect::<Vec<u8>>());
    assert_eq!((u, v), (vec![1, 3], vec![2, 4]));
}

#[test]
fn decode_mjpeg_and_garbage() {
    let jpeg = std::fs::read(concat!(
        env!("CARGO_MANIFEST_DIR"),
        "/../../fixtures/media/camera_frame_420.jpg"
    ))
    .expect("the fixture");
    let frame = decode::to_i420(PixelLayout::Mjpeg, 1920, 1080, 0, &jpeg, 9).expect("decodes");
    assert_eq!(
        (frame.width, frame.height, frame.timestamp_us),
        (1920, 1080, 9)
    );
    assert_eq!(frame.format(), PixelFormat::I420);
    for layout in [
        PixelLayout::Mjpeg,
        PixelLayout::Yuyv,
        PixelLayout::Uyvy,
        PixelLayout::Nv12,
        PixelLayout::I420,
        PixelLayout::Other(0),
    ] {
        assert!(
            decode::to_i420(layout, 640, 480, 1280, &[1, 2, 3], 0).is_err(),
            "{layout:?}"
        );
    }
    assert!(decode::to_i420(PixelLayout::Yuyv, 0, 0, 0, &[], 0).is_err());
    // A stride smaller than a row is an error, not a panic.
    assert!(decode::to_i420(PixelLayout::Nv12, 4, 2, 2, &[0; 64], 0).is_err());
}

#[test]
fn forbidden_switch_values() {
    use std::ffi::OsStr;
    assert_eq!(forbidden_by(None), None);
    assert_eq!(forbidden_by(Some(OsStr::new(""))), None);
    assert_eq!(forbidden_by(Some(OsStr::new("0"))), None);
    for on in ["1", "yes", "true"] {
        assert_eq!(
            forbidden_by(Some(OsStr::new(on))),
            Some(CameraError::Unsupported(
                "forbidden by FLUXER_CAMERA_FORBID".into()
            ))
        );
    }
    assert_eq!(
        forbidden(),
        forbidden_by(std::env::var_os("FLUXER_CAMERA_FORBID").as_deref())
    );
}
