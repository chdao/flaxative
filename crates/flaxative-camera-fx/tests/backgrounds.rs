//! Custom backgrounds: cover fitting and still pictures (plan Task 3, spec §3.4, §7, §9.4), and
//! animated GIF and WebP backgrounds (plan Task 12, spec §3.5, §7, §10).

use std::io::Cursor;
use std::sync::Arc;
use std::time::{Duration, Instant};

use flaxative_camera_fx::background::{
    Animated, BackgroundError, BackgroundSource, CoverRect, DELAY_MAX, DELAY_MIN, MAX_DURATION,
    MAX_EDGE, MAX_FRAMES, MAX_PIXELS, MAX_TOTAL_PIXELS, Still, cover, webp_is_animated,
};
use image::{ImageFormat, Rgba, RgbaImage};

fn encode(img: &RgbaImage, format: ImageFormat) -> Vec<u8> {
    let mut out = Cursor::new(Vec::new());
    img.write_to(&mut out, format).expect("encode");
    out.into_inner()
}

#[test]
fn cover_fit_on_wider_taller_and_equal() {
    // A 4:3 picture behind a 16:9 frame: full width, the middle rows.
    assert_eq!(
        cover((400, 300), (1280, 720)),
        CoverRect {
            x: 0,
            y: 37,
            width: 400,
            height: 225
        }
    );
    // A 16:9 picture behind a 3:4 (portrait) frame: full height, the middle columns.
    assert_eq!(
        cover((1920, 1080), (360, 480)),
        CoverRect {
            x: 555,
            y: 0,
            width: 810,
            height: 1080
        }
    );
    // The same aspect ratio: the whole picture.
    assert_eq!(
        cover((640, 360), (1280, 720)),
        CoverRect {
            x: 0,
            y: 0,
            width: 640,
            height: 360
        }
    );
    // Degenerate sizes do not panic and stay inside the picture.
    assert_eq!(
        cover((1, 1), (1920, 1080)),
        CoverRect {
            x: 0,
            y: 0,
            width: 1,
            height: 1
        }
    );
    let r = cover((5000, 1), (1, 5000));
    assert!(r.width >= 1 && r.x + r.width <= 5000 && r.height == 1);
    assert_eq!(
        cover((0, 0), (10, 10)),
        CoverRect {
            x: 0,
            y: 0,
            width: 0,
            height: 0
        }
    );
}

#[test]
fn a_still_converts_once_per_size() {
    let img = RgbaImage::from_pixel(64, 48, Rgba([10, 200, 30, 255]));
    let mut still = Still::decode(&encode(&img, ImageFormat::Png)).expect("decode");
    assert_eq!(still.size(), (64, 48));
    let a = still.frame(Duration::ZERO, 320, 180).expect("planes");
    let b = still
        .frame(Duration::from_secs(5), 320, 180)
        .expect("planes");
    assert!(
        a.shares_planes_with(&b),
        "the same size is not converted again"
    );
    let c = still.frame(Duration::ZERO, 160, 90).expect("planes");
    assert_eq!((c.width(), c.height()), (160, 90));
    assert!(!a.shares_planes_with(&c));
    let d = still.frame(Duration::ZERO, 160, 90).expect("planes");
    assert!(c.shares_planes_with(&d));
    assert!(
        still.frame(Duration::ZERO, 0, 90).is_none(),
        "no frame of no size"
    );
}

#[test]
fn a_still_is_cover_fitted_and_converted_to_i420() {
    // Left half red, right half blue, 200 × 100, behind a square frame: the middle 100 × 100,
    // so red on the left half of the frame and blue on the right.
    let img = RgbaImage::from_fn(200, 100, |x, _| {
        if x < 100 {
            Rgba([255, 0, 0, 255])
        } else {
            Rgba([0, 0, 255, 255])
        }
    });
    let mut still = Still::decode(&encode(&img, ImageFormat::Png)).unwrap();
    let p = still.frame(Duration::ZERO, 100, 100).unwrap();
    let y = |x: usize| p.y()[50 * 100 + x];
    // BT.601 limited: red Y 82, blue Y 41.
    assert!((i32::from(y(10)) - 82).abs() <= 2, "red: {}", y(10));
    assert!((i32::from(y(90)) - 41).abs() <= 2, "blue: {}", y(90));
    assert!(p.v()[25 * 50 + 5] > 200, "red has a high V");
    assert!(p.u()[25 * 50 + 45] > 200, "blue has a high U");
    // JPEG, GIF and WebP decode too.
    for format in [ImageFormat::Jpeg, ImageFormat::Gif, ImageFormat::WebP] {
        let rgb = image::DynamicImage::ImageRgba8(img.clone());
        let bytes = if format == ImageFormat::Jpeg {
            let mut out = Cursor::new(Vec::new());
            rgb.to_rgb8().write_to(&mut out, format).unwrap();
            out.into_inner()
        } else {
            encode(&img, format)
        };
        let mut s = Still::decode(&bytes).unwrap_or_else(|e| panic!("{format:?}: {e}"));
        assert!(s.frame(Duration::ZERO, 64, 36).is_some(), "{format:?}");
    }
}

#[test]
fn a_still_that_does_not_decode_is_an_error() {
    assert_eq!(
        Still::decode(b"").unwrap_err(),
        BackgroundError::Unsupported
    );
    assert_eq!(
        Still::decode(b"hello, this is not a picture").unwrap_err(),
        BackgroundError::Unsupported
    );
    // A PNG cut short after its header.
    let png = encode(
        &RgbaImage::from_pixel(32, 32, Rgba([1, 2, 3, 255])),
        ImageFormat::Png,
    );
    assert_eq!(
        Still::decode(&png[..png.len() / 2]).unwrap_err(),
        BackgroundError::Undecodable
    );
    // A format the gallery does not take (BMP's magic).
    assert_eq!(
        Still::decode(b"BM\0\0\0\0\0\0\0\0\0\0\0\0").unwrap_err(),
        BackgroundError::Unsupported
    );
    // The error names a kind, never bytes or a path.
    assert_eq!(format!("{:?}", BackgroundError::Undecodable), "Undecodable");
}

/// CRC-32 (ISO-HDLC), as PNG chunks carry it.
fn crc32(bytes: &[u8]) -> u32 {
    let mut crc = 0xFFFF_FFFFu32;
    for &b in bytes {
        crc ^= u32::from(b);
        for _ in 0..8 {
            crc = if crc & 1 == 1 {
                (crc >> 1) ^ 0xEDB8_8320
            } else {
                crc >> 1
            };
        }
    }
    !crc
}

/// A PNG of a few dozen bytes whose header claims `width × height`: an image data chunk of
/// four bytes follows, not the pixels.
fn png_header_only(width: u32, height: u32) -> Vec<u8> {
    let mut out = b"\x89PNG\r\n\x1a\n".to_vec();
    let mut chunk = b"IHDR".to_vec();
    chunk.extend_from_slice(&width.to_be_bytes());
    chunk.extend_from_slice(&height.to_be_bytes());
    chunk.extend_from_slice(&[8, 6, 0, 0, 0]);
    out.extend_from_slice(&13u32.to_be_bytes());
    out.extend_from_slice(&chunk);
    out.extend_from_slice(&crc32(&chunk).to_be_bytes());
    let idat = b"IDAT\x78\x9c\x00\x00";
    out.extend_from_slice(&4u32.to_be_bytes());
    out.extend_from_slice(idat);
    out.extend_from_slice(&crc32(idat).to_be_bytes());
    out.extend_from_slice(&0u32.to_be_bytes());
    out.extend_from_slice(b"IEND");
    out.extend_from_slice(&crc32(b"IEND").to_be_bytes());
    out
}

#[test]
fn a_huge_still_is_refused() {
    assert_eq!(MAX_EDGE, 8192);
    assert_eq!(MAX_PIXELS, 32_000_000);
    for (w, h) in [(20_000, 20_000), (8193, 10), (10, 8193), (8000, 5000)] {
        let bytes = png_header_only(w, h);
        assert!(bytes.len() < 100, "{} bytes", bytes.len());
        assert_eq!(
            Still::decode(&bytes).unwrap_err(),
            BackgroundError::TooLarge {
                width: w,
                height: h
            },
            "{w}x{h}"
        );
    }
    // At the limits, the header passes and the missing pixels are what fails.
    for (w, h) in [(8192, 2), (2, 8192)] {
        assert_eq!(
            Still::decode(&png_header_only(w, h)).unwrap_err(),
            BackgroundError::Undecodable,
            "{w}x{h}"
        );
    }
}

#[test]
fn debug_shows_no_pixels() {
    let img = RgbaImage::from_pixel(8, 8, Rgba([9, 9, 9, 255]));
    let mut still = Still::decode(&encode(&img, ImageFormat::Png)).unwrap();
    assert_eq!(format!("{still:?}"), "Still { width: 8, height: 8, .. }");
    let planes = still.frame(Duration::ZERO, 4, 4).unwrap();
    assert_eq!(format!("{planes:?}"), "Planes { width: 4, height: 4, .. }");
}

// --- Animated backgrounds (plan Task 12) ---------------------------------------------------

/// A GIF of `canvas` whose frames are each one pixel at the origin, of one grey (its own
/// colour table), shown for `delay` centiseconds. Written by hand so that a file of thousands
/// of frames costs nothing to make.
fn gif(canvas: (u16, u16), frames: impl IntoIterator<Item = (u16, u8)>) -> Vec<u8> {
    let mut out = b"GIF89a".to_vec();
    out.extend_from_slice(&canvas.0.to_le_bytes());
    out.extend_from_slice(&canvas.1.to_le_bytes());
    // No global colour table, background 0, no aspect ratio.
    out.extend_from_slice(&[0x00, 0, 0]);
    for (delay, grey) in frames {
        // Graphic control extension: no transparency, the delay.
        out.extend_from_slice(&[0x21, 0xF9, 4, 0x00]);
        out.extend_from_slice(&delay.to_le_bytes());
        out.extend_from_slice(&[0, 0]);
        // A 1 × 1 image at the origin with a local colour table of two entries.
        out.extend_from_slice(&[0x2C, 0, 0, 0, 0, 1, 0, 1, 0, 0x80]);
        out.extend_from_slice(&[grey, grey, grey, 0, 0, 0]);
        // LZW, minimum code size 2: clear, index 0, end.
        out.extend_from_slice(&[0x02, 0x02, 0x44, 0x01, 0x00]);
    }
    out.push(0x3B);
    out
}

fn arc(bytes: Vec<u8>) -> Arc<[u8]> {
    Arc::from(bytes)
}

/// BT.601 limited-range luma of a grey.
fn luma_of(grey: u8) -> i32 {
    16 + (i32::from(grey) * 219 + 127) / 255
}

/// The luma in the middle of the background at `at`.
fn luma_at(animated: &mut Animated, at: Duration) -> i32 {
    let planes = animated
        .frame(at, 8, 8)
        .unwrap_or_else(|| panic!("a frame at {at:?}"));
    i32::from(planes.y()[4 * 8 + 4])
}

fn assert_grey(animated: &mut Animated, at_ms: u64, grey: u8) {
    let got = luma_at(animated, Duration::from_millis(at_ms));
    assert!(
        (got - luma_of(grey)).abs() <= 2,
        "at {at_ms} ms: luma {got}, want grey {grey} ({})",
        luma_of(grey)
    );
}

#[test]
fn the_limits_are_the_originals() {
    assert_eq!(MAX_FRAMES, 300);
    assert_eq!(MAX_TOTAL_PIXELS, 32_000_000);
    assert_eq!(MAX_DURATION, Duration::from_secs(60));
    assert_eq!(DELAY_MIN, Duration::from_millis(20));
    assert_eq!(DELAY_MAX, Duration::from_secs(10));
}

#[test]
fn the_frame_at_a_time_follows_the_delays() {
    // 100 ms of black, 200 ms of grey 100, 50 ms of grey 200: 350 ms in all.
    let mut animated = Animated::open(arc(gif((1, 1), [(10, 0), (20, 100), (5, 200)]))).unwrap();
    assert_eq!(animated.size(), (1, 1));
    assert_eq!(animated.frame_count(), 3);
    assert_eq!(animated.duration(), Duration::from_millis(350));
    for (at, grey) in [
        (0, 0),
        (99, 0),
        (100, 100),
        (299, 100),
        (300, 200),
        (349, 200),
    ] {
        assert_grey(&mut animated, at, grey);
    }
}

#[test]
fn delays_are_clamped() {
    let animated = Animated::open(arc(gif((1, 1), [(0, 0), (3000, 100), (1, 200)]))).unwrap();
    // 0 → 20 ms, 30 s → 10 s, 10 ms → 20 ms.
    assert_eq!(
        animated.duration(),
        Duration::from_millis(20) + Duration::from_secs(10) + Duration::from_millis(20)
    );
    let mut animated = animated;
    assert_grey(&mut animated, 0, 0);
    assert_grey(&mut animated, 19, 0);
    assert_grey(&mut animated, 20, 100);
    assert_grey(&mut animated, 10_019, 100);
    assert_grey(&mut animated, 10_020, 200);
}

#[test]
fn it_loops_by_time_modulo_the_total() {
    let greys = [0u8, 50, 100, 150, 200];
    // Five frames of 40 ms: 200 ms.
    let mut animated = Animated::open(arc(gif((1, 1), greys.iter().map(|&g| (4, g))))).unwrap();
    // Three loops in steps of 7 ms, then a jump back to the start of a loop, then far ahead.
    for at in (0..600).step_by(7) {
        let grey = greys[((at % 200) / 40) as usize];
        assert_grey(&mut animated, at, grey);
    }
    assert_grey(&mut animated, 1_000, 0);
    assert_grey(&mut animated, 1_000 + 199, 200);
    assert_grey(&mut animated, 3_600_000 + 41, 50);
}

#[test]
fn animation_limits() {
    // 301 frames: the first 300 are kept and loop.
    let animated =
        Animated::open(arc(gif((1, 1), (0..301).map(|i| (2, (i % 256) as u8))))).unwrap();
    assert_eq!(animated.frame_count(), MAX_FRAMES);
    assert_eq!(animated.duration(), Duration::from_millis(20 * 300));

    // 400 × 300 = 120,000 pixels a frame: 266 frames fit in 32,000,000.
    let animated = Animated::open(arc(gif((400, 300), (0..300).map(|_| (2, 9))))).unwrap();
    assert_eq!(animated.frame_count(), 266);

    // Seven frames of 10 s: six fit in 60 s, and the last of them plays.
    let mut animated = Animated::open(arc(gif((1, 1), (0..7).map(|i| (1000, i * 30))))).unwrap();
    assert_eq!(animated.frame_count(), 6);
    assert_eq!(animated.duration(), MAX_DURATION);
    assert_grey(&mut animated, 59_999, 150);
    assert_grey(&mut animated, 60_000, 0);

    // A canvas too large by its header is refused before any frame is decoded.
    for (w, h) in [(8193, 1), (1, 8193), (6000, 6000)] {
        assert_eq!(
            Animated::open(arc(gif((w, h), [(2, 0)]))).unwrap_err(),
            BackgroundError::TooLarge {
                width: u32::from(w),
                height: u32::from(h)
            },
            "{w}x{h}"
        );
    }
}

#[test]
fn a_gif_with_100_000_declared_frames_does_not_hang() {
    let bytes = gif((1, 1), (0..100_000u32).map(|i| (0, (i % 256) as u8)));
    assert!(bytes.len() < 10 * 1024 * 1024, "{} bytes", bytes.len());
    let started = Instant::now();
    let mut animated = Animated::open(arc(bytes)).unwrap();
    assert_eq!(animated.frame_count(), MAX_FRAMES);
    assert_eq!(animated.duration(), Duration::from_millis(20 * 300));
    assert_grey(&mut animated, 0, 0);
    assert_grey(&mut animated, 20 * 299, (299 % 256) as u8);
    assert_grey(&mut animated, 20 * 300, 0);
    assert!(
        started.elapsed() < Duration::from_secs(5),
        "took {:?}",
        started.elapsed()
    );
}

#[test]
fn memory_stays_bounded() {
    // 40 frames of 20 ms on a 64 × 64 canvas, played through three loops at camera-like steps,
    // at two frame sizes, with a jump.
    let mut animated = Animated::open(arc(gif((64, 64), (0..40).map(|i| (2, i * 6))))).unwrap();
    for at in (0..2_400).step_by(13) {
        let (w, h) = if at % 2 == 0 { (32, 18) } else { (16, 16) };
        assert!(animated.frame(Duration::from_millis(at), w, h).is_some());
    }
    assert!(
        animated
            .frame(Duration::from_millis(100_000), 8, 8)
            .is_some()
    );
    let peak = animated.peak_frames_held();
    assert!(
        (1..=2).contains(&peak),
        "{peak} decoded frames were alive at once"
    );
}

#[test]
fn bad_gifs_are_errors_not_panics() {
    assert_eq!(
        Animated::open(arc(b"not a gif at all".to_vec())).unwrap_err(),
        BackgroundError::Unsupported
    );
    assert_eq!(
        Animated::open(arc(Vec::new())).unwrap_err(),
        BackgroundError::Unsupported
    );
    // A header and no frame.
    assert_eq!(
        Animated::open(arc(gif((4, 4), []))).unwrap_err(),
        BackgroundError::Undecodable
    );
    // A canvas of no size.
    assert_eq!(
        Animated::open(arc(gif((0, 4), [(2, 0)]))).unwrap_err(),
        BackgroundError::Undecodable
    );
    // Cut in the middle of its third frame: the two whole frames play.
    let whole = gif((1, 1), [(2, 0), (2, 100), (2, 200)]);
    let cut = whole[..whole.len() - 8].to_vec();
    let mut animated = Animated::open(arc(cut)).unwrap();
    assert_eq!(animated.frame_count(), 2);
    assert_grey(&mut animated, 20, 100);
    assert_grey(&mut animated, 40, 0);
    // Every prefix of a file opens or is an error.
    for end in 0..whole.len() {
        let _ = Animated::open(arc(whole[..end].to_vec()));
    }
    assert_eq!(
        format!("{:?}", Animated::open(arc(whole)).unwrap()),
        "Animated { width: 1, height: 1, frames: 3, duration_ms: 60, .. }"
    );
}

/// A lossless WebP bitstream (`VP8L` chunk, header included) of a `w × h` picture of one
/// grey, cut from what `image` encodes.
fn vp8l_chunk(w: u32, h: u32, grey: u8) -> Vec<u8> {
    let mut out = Cursor::new(Vec::new());
    image::RgbImage::from_pixel(w, h, image::Rgb([grey, grey, grey]))
        .write_to(&mut out, ImageFormat::WebP)
        .unwrap();
    let file = out.into_inner();
    let mut at = 12;
    while at + 8 <= file.len() {
        let size = u32::from_le_bytes(file[at + 4..at + 8].try_into().unwrap()) as usize;
        let end = at + 8 + size + size % 2;
        if &file[at..at + 4] == b"VP8L" {
            return file[at..end.min(file.len())].to_vec();
        }
        at = end;
    }
    panic!("no VP8L chunk");
}

fn u24(n: u32) -> [u8; 3] {
    let b = n.to_le_bytes();
    [b[0], b[1], b[2]]
}

fn chunk(fourcc: &[u8; 4], payload: &[u8]) -> Vec<u8> {
    let mut out = fourcc.to_vec();
    out.extend_from_slice(&(payload.len() as u32).to_le_bytes());
    out.extend_from_slice(payload);
    if payload.len() % 2 == 1 {
        out.push(0);
    }
    out
}

/// An animated WebP of `w × h`, a frame of one grey for each `(delay_ms, grey)`.
fn animated_webp(w: u32, h: u32, frames: &[(u32, u8)]) -> Vec<u8> {
    let mut vp8x = vec![0x02, 0, 0, 0];
    vp8x.extend_from_slice(&u24(w - 1));
    vp8x.extend_from_slice(&u24(h - 1));
    let mut body = b"WEBP".to_vec();
    body.extend(chunk(b"VP8X", &vp8x));
    body.extend(chunk(b"ANIM", &[0, 0, 0, 0, 0, 0]));
    for &(delay, grey) in frames {
        let mut anmf = Vec::new();
        anmf.extend_from_slice(&u24(0));
        anmf.extend_from_slice(&u24(0));
        anmf.extend_from_slice(&u24(w - 1));
        anmf.extend_from_slice(&u24(h - 1));
        anmf.extend_from_slice(&u24(delay));
        // Do not blend, do not dispose.
        anmf.push(0x02);
        anmf.extend(vp8l_chunk(w, h, grey));
        body.extend(chunk(b"ANMF", &anmf));
    }
    let mut out = b"RIFF".to_vec();
    out.extend_from_slice(&(body.len() as u32).to_le_bytes());
    out.extend(body);
    out
}

#[test]
fn webp_animation_flag() {
    let animated = animated_webp(4, 4, &[(100, 0), (100, 200)]);
    assert!(webp_is_animated(&animated));
    // The flag alone, and an `ANMF` chunk without the flag.
    let mut flag = b"RIFF\0\0\0\0WEBPVP8X\x0a\0\0\0\x02".to_vec();
    flag.extend_from_slice(&[0; 9]);
    assert!(webp_is_animated(&flag));
    let mut anmf = b"RIFF\0\0\0\0WEBPVP8X\x0a\0\0\0\x00".to_vec();
    anmf.extend_from_slice(&[0; 9]);
    anmf.extend_from_slice(b"ANIM\x06\0\0\0\0\0\0\0\0\0ANMF\0\0\0\0");
    assert!(webp_is_animated(&anmf));
    // A still, something else, a torn chunk size.
    let still = encode(
        &RgbaImage::from_pixel(4, 4, Rgba([1, 2, 3, 255])),
        ImageFormat::WebP,
    );
    assert!(!webp_is_animated(&still));
    assert!(!webp_is_animated(&gif((1, 1), [(2, 0)])));
    assert!(!webp_is_animated(b""));
    assert!(!webp_is_animated(b"RIFF\0\0\0\0WEBPVP8 \xff\xff\xff\xff"));
}

#[test]
fn an_animated_webp_plays() {
    let bytes = animated_webp(4, 4, &[(100, 0), (0, 100), (30_000, 200)]);
    let mut animated = Animated::open(arc(bytes)).unwrap();
    assert_eq!(animated.size(), (4, 4));
    assert_eq!(animated.frame_count(), 3);
    assert_eq!(
        animated.duration(),
        Duration::from_millis(100 + 20) + DELAY_MAX
    );
    assert_grey(&mut animated, 50, 0);
    assert_grey(&mut animated, 110, 100);
    assert_grey(&mut animated, 5_000, 200);
    assert_grey(&mut animated, 10_120 + 50, 0);
}

#[test]
fn a_static_webp_is_a_still() {
    let still = encode(
        &RgbaImage::from_pixel(4, 4, Rgba([1, 2, 3, 255])),
        ImageFormat::WebP,
    );
    assert!(!webp_is_animated(&still));
    assert_eq!(
        Animated::open(arc(still.clone())).unwrap_err(),
        BackgroundError::Unsupported,
        "not an animation: a still"
    );
    assert!(Still::decode(&still).is_ok());
}
