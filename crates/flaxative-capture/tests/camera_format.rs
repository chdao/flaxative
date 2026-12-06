//! Camera mode selection (`camera::format`, Camera spec §7.3), the fit to the target (never a
//! crop) and the decoding of a delivered buffer (`camera::decode`, §7.4). Pure: no device.

use flaxative_capture::camera::decode;
use flaxative_capture::camera::format::{self, FrameInterval, Mode, PixelLayout};
use flaxative_capture::camera::{CameraError, CameraTarget, forbidden, forbidden_by};
use flaxative_video::pattern::{TestPattern, is_mirrored, read_counter};
use flaxative_video::{FrameData, PixelFormat, VideoFrame};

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

/// #999: the other raw layouts decode to the same frame as YUYV: YVYU and VYUY (packed
/// 4:2:2 in other orders, rows padded), NV21 and YV12 (V before U) and P010 (16-bit
/// samples, read at 8 bits).
#[test]
fn decode_more_layouts_to_the_same_frame() {
    let (w, h) = (4u32, 2u32);
    let y: Vec<u8> = (0..8).map(|i| 16 + 16 * i).collect();
    let (us, vs) = ([100u8, 110], [200u8, 210]);
    // Packed 4:2:2 with each row padded to 12 bytes; `order` places Y0, U, Y1, V.
    let packed = |order: [usize; 4]| -> Vec<u8> {
        let mut data = Vec::new();
        for row in 0..2 {
            for pair in 0..2 {
                let i = row * 4 + pair * 2;
                let yuyv = [y[i], us[pair], y[i + 1], vs[pair]];
                let mut group = [0u8; 4];
                for (from, &to) in order.iter().enumerate() {
                    group[to] = yuyv[from];
                }
                data.extend(group);
            }
            data.extend([9u8; 4]);
        }
        data
    };
    let yvyu = packed([0, 3, 2, 1]);
    let vyuy = packed([1, 2, 3, 0]);
    let mut nv21 = y.clone();
    nv21.extend_from_slice(&[200, 100, 210, 110]);
    let mut yv12 = y.clone();
    yv12.extend_from_slice(&[200, 210, 100, 110]);
    // P010: each 8-bit value in the high byte, noise in the low bits.
    let mut p010: Vec<u8> = y.iter().flat_map(|&v| [0x3f, v]).collect();
    p010.extend([0x40, 100, 0x40, 200, 0x40, 110, 0x40, 210]);
    let want = (y.clone(), us.to_vec(), vs.to_vec());
    for (layout, data, stride) in [
        (PixelLayout::Yvyu, &yvyu, 12),
        (PixelLayout::Vyuy, &vyuy, 12),
        (PixelLayout::Nv21, &nv21, w),
        (PixelLayout::Yv12, &yv12, w),
        (PixelLayout::P010, &p010, w * 2),
    ] {
        let frame = decode::to_i420(layout, w, h, stride, data, 42).expect("decodes");
        assert_eq!((frame.width, frame.height, frame.timestamp_us), (w, h, 42));
        assert_eq!(planes(&frame), want, "{layout:?}");
    }
}

/// #999: grey is the luma with neutral chroma; the three RGB layouts give the same frame
/// for the same picture, in limited range.
#[test]
fn decode_grey_and_rgb() {
    // Grey 3 × 2, rows padded to 4 bytes.
    let grey = [10u8, 20, 30, 0, 40, 50, 60, 0];
    let frame = decode::to_i420(PixelLayout::Grey, 3, 2, 4, &grey, 0).expect("decodes");
    assert_eq!(
        planes(&frame),
        (vec![10, 20, 30, 40, 50, 60], vec![128; 2], vec![128; 2])
    );

    // 2 × 2: white, red / green, blue.
    let pixels: [[u8; 3]; 4] = [[255, 255, 255], [255, 0, 0], [0, 255, 0], [0, 0, 255]];
    let rgb: Vec<u8> = pixels.iter().flatten().copied().collect();
    let bgr: Vec<u8> = pixels.iter().flat_map(|&[r, g, b]| [b, g, r]).collect();
    let bgrx: Vec<u8> = pixels.iter().flat_map(|&[r, g, b]| [b, g, r, 7]).collect();
    let a = decode::to_i420(PixelLayout::Rgb24, 2, 2, 6, &rgb, 0).expect("RGB3");
    let b = decode::to_i420(PixelLayout::Bgr24, 2, 2, 6, &bgr, 0).expect("BGR3");
    let c = decode::to_i420(PixelLayout::Bgrx, 2, 2, 8, &bgrx, 0).expect("XR24");
    assert_eq!(planes(&a), planes(&b));
    assert_eq!(planes(&a), planes(&c));
    let (y, _, _) = planes(&a);
    assert_eq!(y[0], 235, "white");
    assert!(y[2] > y[1] && y[1] > y[3], "green, red, blue: {y:?}");

    // Short buffers and short strides are errors, never panics.
    for layout in [
        PixelLayout::Yvyu,
        PixelLayout::Vyuy,
        PixelLayout::Nv21,
        PixelLayout::Yv12,
        PixelLayout::P010,
        PixelLayout::Grey,
        PixelLayout::Rgb24,
        PixelLayout::Bgr24,
        PixelLayout::Bgrx,
    ] {
        assert!(
            decode::to_i420(layout, 640, 480, 2560, &[1, 2, 3], 0).is_err(),
            "{layout:?}"
        );
        assert!(
            decode::to_i420(layout, 4, 2, 1, &[0; 256], 0).is_err(),
            "{layout:?} with a short stride"
        );
    }
}

/// #999: raw Bayer in its four orders gives each 2 × 2 block its red, green and blue; the
/// last column and row of an odd size take the last whole block's colour.
#[test]
fn decode_bayer() {
    use flaxative_capture::camera::format::BayerOrder;
    // One colour (R 200, G 100 and 120, B 50) laid out in each order, 3 × 3 with rows
    // padded to 4 bytes; the third row and column belong to no block of their own.
    let block = |order: BayerOrder| -> [u8; 4] {
        match order {
            BayerOrder::Bggr => [50, 100, 120, 200],
            BayerOrder::Gbrg => [100, 50, 200, 120],
            BayerOrder::Grbg => [100, 200, 50, 120],
            BayerOrder::Rggb => [200, 100, 120, 50],
        }
    };
    let frames: Vec<_> = [
        BayerOrder::Bggr,
        BayerOrder::Gbrg,
        BayerOrder::Grbg,
        BayerOrder::Rggb,
    ]
    .into_iter()
    .map(|order| {
        let [a, b, c, d] = block(order);
        let data = [a, b, a, 0, c, d, c, 0, a, b, a, 0];
        decode::to_i420(PixelLayout::Bayer(order), 3, 3, 4, &data, 0).expect("decodes")
    })
    .collect();
    for frame in &frames[1..] {
        assert_eq!(planes(frame), planes(&frames[0]));
    }
    let (y, u, v) = planes(&frames[0]);
    assert!(y.iter().all(|&value| value == y[0]), "one colour: {y:?}");
    // Reddish orange: V above neutral, U below.
    assert!(v[0] > 128 && u[0] < 128, "u {u:?} v {v:?}");
    assert!(
        decode::to_i420(PixelLayout::Bayer(BayerOrder::Rggb), 1, 1, 1, &[0], 0).is_err(),
        "a frame smaller than a block"
    );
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
