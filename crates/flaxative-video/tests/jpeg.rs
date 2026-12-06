//! Preview JPEGs: the original's size and byte budget (spec §3.6, `previewEncoding.ts`).

use flaxative_video::jpeg::{JpegError, PreviewBudget, preview_jpeg, preview_jpeg_with};
use flaxative_video::pattern::{TestPattern, read_counter};
use flaxative_video::{FrameData, VideoFrame};

fn noise_bgra(w: u32, h: u32) -> VideoFrame {
    let mut state = 0x2545_f491_4f6c_dd1du64;
    let data = (0..w * h * 4)
        .map(|_| {
            state ^= state << 13;
            state ^= state >> 7;
            state ^= state << 17;
            state as u8
        })
        .collect();
    VideoFrame::bgra(w, h, 0, data)
}

fn decode(bytes: &[u8]) -> image::RgbImage {
    assert_eq!(&bytes[..2], &[0xFF, 0xD8], "not a JPEG");
    image::load_from_memory_with_format(bytes, image::ImageFormat::Jpeg)
        .expect("decodable JPEG")
        .to_rgb8()
}

#[test]
fn preview_jpeg_respects_size_and_bytes_budget() {
    let budget = PreviewBudget::default();
    assert_eq!(budget.max_bytes, 1_000_000);
    assert_eq!(budget.max_dimension, 640);
    assert_eq!(budget.min_dimension, 160);
    assert_eq!(budget.attempts, 6);

    let jpeg = preview_jpeg(&noise_bgra(3840, 2160)).unwrap();
    assert!(jpeg.len() <= 1_000_000, "{} bytes", jpeg.len());
    let img = decode(&jpeg);
    assert_eq!((img.width(), img.height()), (640, 360));
}

#[test]
fn small_frames_are_not_upscaled() {
    let jpeg = preview_jpeg(&TestPattern::new(320, 200).frame(3)).unwrap();
    let img = decode(&jpeg);
    assert_eq!((img.width(), img.height()), (320, 200));
}

#[test]
fn tight_budget_lowers_quality_then_size() {
    let frame = noise_bgra(1920, 1080);
    let full = preview_jpeg(&frame).unwrap();

    // Just under the first attempt's size: a lower quality at the same size fits.
    let budget = PreviewBudget {
        max_bytes: full.len() - 1,
        ..PreviewBudget::default()
    };
    let lower = preview_jpeg_with(&frame, &budget).unwrap();
    assert!(lower.len() < full.len());
    assert_eq!(decode(&lower).width(), 640);

    // Under the lowest quality's size at 640 px: the picture shrinks (×0.8 per attempt).
    let lowest = preview_jpeg_with(
        &frame,
        &PreviewBudget {
            quality_start: 40,
            attempts: 1,
            max_bytes: usize::MAX,
            ..PreviewBudget::default()
        },
    )
    .unwrap();
    assert_eq!(decode(&lowest).width(), 640);
    let budget = PreviewBudget {
        max_bytes: lowest.len() - 1,
        ..PreviewBudget::default()
    };
    let small = preview_jpeg_with(&frame, &budget).unwrap();
    assert!(small.len() < lowest.len());
    let img = decode(&small);
    assert!(img.width() < 640 && img.width() >= 160, "{}", img.width());

    // Impossible: every attempt is over budget.
    let budget = PreviewBudget {
        max_bytes: 100,
        ..PreviewBudget::default()
    };
    assert!(matches!(
        preview_jpeg_with(&frame, &budget),
        Err(JpegError::OverBudget { attempts: 6, .. })
    ));
}

#[test]
fn preview_keeps_the_picture() {
    let frame = TestPattern::new(1280, 720).frame(1234);
    let jpeg = preview_jpeg(&frame).unwrap();
    let img = decode(&jpeg);
    let back = VideoFrame::rgba(
        img.width(),
        img.height(),
        0,
        image::DynamicImage::ImageRgb8(img).to_rgba8().into_raw(),
    );
    let n = read_counter(&back).expect("counter readable from the JPEG");
    assert!(n.abs_diff(1234) <= 1, "read {n}");
}

#[test]
fn malformed_frame_is_an_error() {
    let frame = VideoFrame {
        width: 100,
        height: 100,
        timestamp_us: 0,
        data: FrameData::Rgba {
            data: vec![0; 16].into(),
            stride: 400,
        },
    };
    assert!(matches!(preview_jpeg(&frame), Err(JpegError::Frame(_))));
}
