//! Camera pixel formats (Camera spec §5.1, §7.4): YUYV and MJPEG to I420, the full-to-limited
//! range pass, the camera test pattern and the `LocalCamera` key.
//!
//! The JPEG fixtures are the camera pattern's frame 5 at 1920×1080, encoded by FFmpeg's MJPEG
//! encoder at 4:2:2 and 4:2:0 with the standard Huffman tables (see the crate's README); they
//! are generated, never photographs.

use std::path::PathBuf;

use flaxative_video::convert::{full_to_limited_range, mjpeg_to_i420, to_rgba, yuyv_to_i420};
use flaxative_video::pattern::{TestPattern, is_mirrored, read_counter};
use flaxative_video::scale::area_downscale;
use flaxative_video::{FrameBus, FrameData, FrameError, VideoFrame, VideoKey};
use proptest::prelude::*;

/// The frame number the JPEG fixtures were made from.
const FIXTURE_FRAME: u32 = 5;

fn fixture(name: &str) -> Vec<u8> {
    let path = PathBuf::from(env!("CARGO_MANIFEST_DIR"))
        .join("../../fixtures/media")
        .join(name);
    std::fs::read(&path).unwrap_or_else(|e| panic!("{}: {e}", path.display()))
}

fn i420_planes(frame: &VideoFrame) -> (&[u8], &[u8], &[u8], [u32; 3]) {
    match &frame.data {
        FrameData::I420 { y, u, v, strides } => (y, u, v, *strides),
        other => panic!("expected I420, got {:?}", other.format()),
    }
}

/// The tightly packed rows of a plane.
fn rows(plane: &[u8], stride: u32, width: u32, height: u32) -> Vec<u8> {
    (0..height as usize)
        .flat_map(|r| {
            let start = r * stride as usize;
            plane[start..start + width as usize].iter().copied()
        })
        .collect()
}

/// Mean absolute difference of two equally sized planes.
fn mean_error(a: &[u8], b: &[u8]) -> f64 {
    assert_eq!(a.len(), b.len());
    let sum: u64 = a
        .iter()
        .zip(b)
        .map(|(x, y)| u64::from(x.abs_diff(*y)))
        .sum();
    sum as f64 / a.len() as f64
}

/// The frame flipped left-right, as a mirroring view would show it.
fn mirror(frame: &VideoFrame) -> VideoFrame {
    let (y, u, v, strides) = i420_planes(frame);
    let (w, h) = (frame.width, frame.height);
    let (cw, ch) = (w.div_ceil(2), h.div_ceil(2));
    let flip = |plane: &[u8], stride: u32, width: u32, height: u32| -> Vec<u8> {
        (0..height as usize)
            .flat_map(|r| {
                let start = r * stride as usize;
                plane[start..start + width as usize]
                    .iter()
                    .rev()
                    .copied()
                    .collect::<Vec<_>>()
            })
            .collect()
    };
    VideoFrame::i420(
        w,
        h,
        frame.timestamp_us,
        flip(y, strides[0], w, h),
        flip(u, strides[1], cw, ch),
        flip(v, strides[2], cw, ch),
    )
}

#[test]
fn yuyv_known_pixels() {
    // 4×2: row 0 is Y 10 20 30 40 with (U, V) (100, 200) and (110, 210); row 1 is
    // Y 50 60 70 80 with (U, V) (103, 205) and (113, 214).
    let data = [
        10, 100, 20, 200, 30, 110, 40, 210, //
        50, 103, 60, 205, 70, 113, 80, 214,
    ];
    let frame = yuyv_to_i420(4, 2, 8, &data, 1234).expect("converts");
    assert_eq!(
        (frame.width, frame.height, frame.timestamp_us),
        (4, 2, 1234)
    );
    let (y, u, v, strides) = i420_planes(&frame);
    assert_eq!(rows(y, strides[0], 4, 2), [10, 20, 30, 40, 50, 60, 70, 80]);
    // Chroma: the rounded mean of the two rows, as libyuv's `YUY2ToI420`.
    assert_eq!(rows(u, strides[1], 2, 1), [102, 112]);
    assert_eq!(rows(v, strides[2], 2, 1), [203, 212]);
}

#[test]
fn yuyv_odd_stride() {
    // 3×3 with a 12-byte stride (8 bytes of pixels, 4 of padding the camera leaves): the odd
    // column's second Y is ignored, the odd row's chroma is its own.
    let pad = [0xEE; 4];
    let mut data = Vec::new();
    for (r, (cu, cv)) in [(1u8, (60u8, 160u8)), (2, (62, 162)), (3, (90, 190))] {
        let base = r * 10;
        data.extend_from_slice(&[base, cu, base + 1, cv, base + 2, cu + 1, 0xFF, cv + 1]);
        data.extend_from_slice(&pad);
    }
    // The last row may end without its padding.
    data.truncate(data.len() - 4);
    let frame = yuyv_to_i420(3, 3, 12, &data, 0).expect("converts");
    let (y, u, v, strides) = i420_planes(&frame);
    assert_eq!(
        rows(y, strides[0], 3, 3),
        [10, 11, 12, 20, 21, 22, 30, 31, 32]
    );
    assert_eq!(rows(u, strides[1], 2, 2), [61, 62, 90, 91]);
    assert_eq!(rows(v, strides[2], 2, 2), [161, 162, 190, 191]);
    assert!(!y.contains(&0xEE) && !y.contains(&0xFF));

    // Malformed input is an error, never a panic.
    assert!(matches!(
        yuyv_to_i420(3, 3, 12, &data[..data.len() - 1], 0),
        Err(FrameError::PlaneTooSmall { .. })
    ));
    assert!(matches!(
        yuyv_to_i420(3, 3, 6, &data, 0),
        Err(FrameError::PlaneTooSmall { .. })
    ));
    assert!(matches!(
        yuyv_to_i420(0, 3, 12, &data, 0),
        Err(FrameError::Empty { .. })
    ));
    assert!(yuyv_to_i420(u32::MAX, u32::MAX, u32::MAX, &data, 0).is_err());
}

#[test]
fn mjpeg_422_and_420_match_pattern() {
    let expected = TestPattern::camera(1920, 1080).frame(FIXTURE_FRAME);
    let (ey, eu, ev, es) = i420_planes(&expected);
    for name in ["camera_frame_422.jpg", "camera_frame_420.jpg"] {
        let frame = mjpeg_to_i420(&fixture(name), 77).unwrap_or_else(|e| panic!("{name}: {e}"));
        assert_eq!(
            (frame.width, frame.height, frame.timestamp_us),
            (1920, 1080, 77)
        );
        let (y, u, v, s) = i420_planes(&frame);
        let ye = mean_error(&rows(y, s[0], 1920, 1080), &rows(ey, es[0], 1920, 1080));
        let ue = mean_error(&rows(u, s[1], 960, 540), &rows(eu, es[1], 960, 540));
        let ve = mean_error(&rows(v, s[2], 960, 540), &rows(ev, es[2], 960, 540));
        // Lossy coding of flat colours: within a level on average, in limited range
        // (a full-range result would be off by about 8 levels of luma).
        assert!(ye < 1.0, "{name}: luma mean error {ye}");
        assert!(ue < 1.0 && ve < 1.0, "{name}: chroma mean error {ue} {ve}");
        assert_eq!(read_counter(&frame), Some(FIXTURE_FRAME), "{name}");
        assert_eq!(is_mirrored(&frame), Some(false), "{name}");
    }
}

/// The JPEG without its DHT segments, as most UVC cameras send MJPEG frames.
fn strip_huffman_tables(jpeg: &[u8]) -> Vec<u8> {
    let mut out = jpeg[..2].to_vec();
    let mut i = 2;
    loop {
        assert_eq!(jpeg[i], 0xFF, "a marker at {i}");
        let marker = jpeg[i + 1];
        if marker == 0xDA {
            out.extend_from_slice(&jpeg[i..]);
            return out;
        }
        let len = usize::from(u16::from_be_bytes([jpeg[i + 2], jpeg[i + 3]]));
        if marker != 0xC4 {
            out.extend_from_slice(&jpeg[i..i + 2 + len]);
        }
        i += 2 + len;
    }
}

#[test]
fn mjpeg_without_huffman_tables_decodes() {
    for name in ["camera_frame_422.jpg", "camera_frame_420.jpg"] {
        let jpeg = fixture(name);
        let stripped = strip_huffman_tables(&jpeg);
        assert!(stripped.len() < jpeg.len(), "{name} had tables to strip");
        let full = mjpeg_to_i420(&jpeg, 0).expect("decodes");
        let bare =
            mjpeg_to_i420(&stripped, 0).unwrap_or_else(|e| panic!("{name} without tables: {e}"));
        assert_eq!(
            bare, full,
            "{name}: the standard tables are the ones it used"
        );
    }
}

#[test]
fn mjpeg_garbage_is_an_error_not_a_panic_on_fixture_damage() {
    let jpeg = fixture("camera_frame_420.jpg");
    // Truncated frames (a camera that drops the end of a frame) and a broken header.
    for cut in [0, 1, 2, 3, 20, 200, jpeg.len() / 2, jpeg.len() - 2] {
        let _ = mjpeg_to_i420(&jpeg[..cut], 0);
    }
    assert!(mjpeg_to_i420(&[], 0).is_err());
    assert!(mjpeg_to_i420(&jpeg[..20], 0).is_err());
    let mut bad_sof = jpeg.clone();
    if let Some(at) = bad_sof.windows(2).position(|w| w == [0xFF, 0xC0]) {
        // Height and width of zero.
        bad_sof[at + 5..at + 9].fill(0);
        assert!(mjpeg_to_i420(&bad_sof, 0).is_err());
    }
}

proptest! {
    #![proptest_config(ProptestConfig::with_cases(256))]

    #[test]
    fn mjpeg_garbage_is_an_error_not_a_panic(bytes in proptest::collection::vec(any::<u8>(), 0..2048)) {
        let _ = mjpeg_to_i420(&bytes, 0);
        // A JPEG start followed by garbage.
        let mut jpeg = vec![0xFF, 0xD8];
        jpeg.extend_from_slice(&bytes);
        let _ = mjpeg_to_i420(&jpeg, 0);
    }
}

#[test]
fn range_pass_maps_0_255_to_16_235() {
    let mut frame = VideoFrame::i420(
        4,
        2,
        9,
        vec![0, 255, 128, 64, 0, 255, 128, 64],
        vec![0, 255],
        vec![128, 255],
    );
    full_to_limited_range(&mut frame);
    let (y, u, v, _) = i420_planes(&frame);
    assert_eq!(&y[..4], [16, 235, 126, 71]);
    assert_eq!(u, [16, 240]);
    assert_eq!(v, [128, 240]);
    assert_eq!(frame.timestamp_us, 9);

    // Shared planes are copied, not changed under another holder.
    let original = VideoFrame::i420(2, 2, 0, vec![0; 4], vec![0], vec![255]);
    let mut copy = original.clone();
    full_to_limited_range(&mut copy);
    assert_eq!(i420_planes(&original).0, [0; 4]);
    assert_eq!(i420_planes(&copy).0, [16; 4]);

    // NV12 too; packed RGB frames have no range to change.
    let mut nv12 = VideoFrame::nv12(2, 2, 0, vec![255; 4], vec![0, 255]);
    full_to_limited_range(&mut nv12);
    let FrameData::Nv12 { y, uv, .. } = &nv12.data else {
        panic!("still NV12");
    };
    assert_eq!((&y[..], &uv[..]), (&[235u8; 4][..], &[16u8, 240][..]));
    let mut rgba = VideoFrame::rgba(1, 1, 0, vec![0, 255, 7, 255]);
    let before = rgba.clone();
    full_to_limited_range(&mut rgba);
    assert_eq!(rgba, before);
}

#[test]
fn camera_pattern_is_asymmetric_and_counts() {
    for (w, h) in [(1920, 1080), (1280, 720), (640, 480), (320, 180)] {
        let pattern = TestPattern::camera(w, h);
        for n in [0, 1, 2, 300, 65_535] {
            let frame = pattern.frame(n);
            frame.validate().expect("well formed");
            assert_eq!((frame.width, frame.height), (w, h));
            assert_eq!(read_counter(&frame), Some(n), "{w}x{h} frame {n}");
            assert_eq!(is_mirrored(&frame), Some(false), "{w}x{h} frame {n}");
            let mirrored = mirror(&frame);
            assert_ne!(mirrored, frame);
            assert_eq!(is_mirrored(&mirrored), Some(true), "{w}x{h} mirrored {n}");
        }
    }
    let frame = TestPattern::camera(1280, 720).frame(42);
    // After the conversions and scaling a view or an encoder applies.
    let rgba = to_rgba(&frame).expect("converts");
    assert_eq!(is_mirrored(&rgba), Some(false));
    assert_eq!(read_counter(&rgba), Some(42));
    let small = area_downscale(&frame, 320, 180);
    assert_eq!(is_mirrored(&small), Some(false));
    assert_eq!(
        is_mirrored(&area_downscale(&mirror(&frame), 320, 180)),
        Some(true)
    );
    // The screen share's pattern is not a camera.
    assert_eq!(is_mirrored(&TestPattern::new(1280, 720).frame(42)), None);
    // Nor is a malformed or tiny frame.
    assert_eq!(
        is_mirrored(&VideoFrame::i420(2, 2, 0, vec![], vec![], vec![])),
        None
    );
    assert_eq!(is_mirrored(&TestPattern::camera(4, 4).frame(0)), None);
}

#[test]
fn local_camera_key_round_trips_on_bus() {
    let bus = FrameBus::new();
    let camera = TestPattern::camera(64, 36).frame(1);
    let share = TestPattern::new(64, 36).frame(1);
    bus.publish(VideoKey::LocalCamera, camera.clone());
    bus.publish(VideoKey::LocalCapture, share.clone());
    assert_ne!(VideoKey::LocalCamera, VideoKey::LocalCapture);
    assert_eq!(
        bus.get(&VideoKey::LocalCamera).expect("published").1,
        camera
    );
    assert_eq!(
        bus.get(&VideoKey::LocalCapture).expect("published").1,
        share
    );
    let first = bus
        .generation(&VideoKey::LocalCamera)
        .expect("a generation");
    bus.publish(VideoKey::LocalCamera, camera.clone());
    assert!(
        bus.generation(&VideoKey::LocalCamera)
            .expect("a generation")
            > first
    );
    bus.remove(&VideoKey::LocalCamera);
    assert!(bus.get(&VideoKey::LocalCamera).is_none());
    assert!(bus.get(&VideoKey::LocalCapture).is_some());
}

/// The cost of `mjpeg_to_i420` on a 1080p frame (Camera spec §7.4, spikes §4). A measurement,
/// not a check: it does nothing unless `FLUXER_MEASURE=1` (the CI's pass of the `#[ignore]`d
/// tests ran it, unoptimised, for 66 s). Run by hand:
///
/// ```text
/// FLUXER_MEASURE=1 cargo test --release -p flaxative-video --test camera_formats -- --ignored --nocapture measure
/// ```
#[test]
#[ignore = "a measurement, run by hand in release with FLUXER_MEASURE=1"]
fn measure_mjpeg_1080p() {
    if std::env::var_os("FLUXER_MEASURE").is_none() {
        println!("FLUXER_MEASURE is not set: skipped");
        return;
    }
    const RUNS: u32 = 60;
    // The fixtures compress far better than a camera's picture, and the decoder's cost grows
    // with the bytes it reads: noise of ±6 and ±20 levels at quality 85 gives frames of about
    // 240 kB and 600 kB, a typical and a heavy 1080p camera frame.
    let noisy = |amplitude: i16| {
        let rgba = to_rgba(&TestPattern::camera(1920, 1080).frame(FIXTURE_FRAME)).expect("rgba");
        let FrameData::Rgba { data, .. } = &rgba.data else {
            unreachable!("to_rgba gives RGBA");
        };
        let mut seed = 0x2545_f491_4f6c_dd1du64;
        let rgb: Vec<u8> = data
            .as_chunks::<4>()
            .0
            .iter()
            .flat_map(|px| {
                seed ^= seed << 13;
                seed ^= seed >> 7;
                seed ^= seed << 17;
                let noise = (seed % (2 * amplitude as u64 + 1)) as i16 - amplitude;
                [px[0], px[1], px[2]].map(|c| (i16::from(c) + noise).clamp(0, 255) as u8)
            })
            .collect();
        let mut out = Vec::new();
        image::codecs::jpeg::JpegEncoder::new_with_quality(&mut out, 85)
            .encode(&rgb, 1920, 1080, image::ExtendedColorType::Rgb8)
            .expect("encodes");
        out
    };
    let cases = [
        ("camera_frame_422.jpg", fixture("camera_frame_422.jpg")),
        ("camera_frame_420.jpg", fixture("camera_frame_420.jpg")),
        ("pattern with noise ±6, 4:2:0 q85", noisy(6)),
        ("pattern with noise ±20, 4:2:0 q85", noisy(20)),
    ];
    for (name, jpeg) in cases {
        let stripped = strip_huffman_tables(&jpeg);
        for (label, data) in [("with tables", &jpeg), ("without tables", &stripped)] {
            let _ = mjpeg_to_i420(data, 0).expect("decodes");
            let mut times: Vec<f64> = (0..RUNS)
                .map(|_| {
                    let start = std::time::Instant::now();
                    let frame = mjpeg_to_i420(data, 0).expect("decodes");
                    std::hint::black_box(frame);
                    start.elapsed().as_secs_f64() * 1000.0
                })
                .collect();
            times.sort_by(f64::total_cmp);
            let mean = times.iter().sum::<f64>() / f64::from(RUNS);
            println!(
                "{name} ({label}, {} bytes): mean {mean:.2} ms, median {:.2} ms, p95 {:.2} ms",
                data.len(),
                times[times.len() / 2],
                times[times.len() * 95 / 100],
            );
        }
    }
}
