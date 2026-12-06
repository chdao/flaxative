//! Conversions, scaling and the test pattern. Expected values come from libyuv itself
//! (`I420ToABGR` / `ARGBToI420` of the prebuilt `webrtc-a545de4` the voice crate links).

use flaxative_video::convert::{bgra_to_i420, i420_to_rgba, nv12_to_i420, to_i420, to_rgba};
use flaxative_video::pattern::{TestPattern, read_counter};
use flaxative_video::scale::area_downscale;
use flaxative_video::{FrameData, FrameError, PixelFormat, VideoFrame};

/// A small deterministic generator, so the tests need no `rand`.
struct Lcg(u64);

impl Lcg {
    fn next_u8(&mut self) -> u8 {
        self.0 = self
            .0
            .wrapping_mul(6364136223846793005)
            .wrapping_add(1442695040888963407);
        (self.0 >> 33) as u8
    }
}

fn i420_planes(frame: &VideoFrame) -> (&[u8], &[u8], &[u8], [u32; 3]) {
    match &frame.data {
        FrameData::I420 { y, u, v, strides } => (y, u, v, *strides),
        other => panic!("expected I420, got {:?}", other.format()),
    }
}

fn packed(frame: &VideoFrame) -> (&[u8], u32) {
    match &frame.data {
        FrameData::Rgba { data, stride } | FrameData::Bgra { data, stride } => (data, *stride),
        other => panic!("expected a packed frame, got {:?}", other.format()),
    }
}

fn solid_i420(w: u32, h: u32, y: u8, u: u8, v: u8) -> VideoFrame {
    let (cw, ch) = (w.div_ceil(2), h.div_ceil(2));
    VideoFrame::i420(
        w,
        h,
        0,
        vec![y; (w * h) as usize],
        vec![u; (cw * ch) as usize],
        vec![v; (cw * ch) as usize],
    )
}

/// BGRA -> I420 -> RGBA of a frame whose 2x2 blocks each have one colour, so 4:2:0
/// subsampling loses nothing and only the rounding of the two conversions remains. Returns the
/// worst difference per channel (R, G, B) and the mean difference over all channels.
fn round_trip(colours: &[[u8; 3]]) -> ([i32; 3], f64) {
    let blocks = colours.len() as u32;
    let (w, h) = (blocks * 2, 2u32);
    let mut bgra = vec![0u8; (w * h * 4) as usize];
    for (bx, &[r, g, b]) in colours.iter().enumerate() {
        for (dx, dy) in [(0, 0), (1, 0), (0, 1), (1, 1)] {
            let i = ((dy * w + bx as u32 * 2 + dx) * 4) as usize;
            bgra[i..i + 4].copy_from_slice(&[b, g, r, 255]);
        }
    }
    let frame = VideoFrame::bgra(w, h, 42, bgra.clone());
    let i420 = bgra_to_i420(&frame).unwrap();
    assert_eq!(i420.format(), PixelFormat::I420);
    assert_eq!((i420.width, i420.height, i420.timestamp_us), (w, h, 42));
    let rgba = i420_to_rgba(&i420).unwrap();
    let (out, stride) = packed(&rgba);
    assert_eq!(stride, w * 4);
    let (mut worst, mut total) = ([0i32; 3], 0i64);
    for p in 0..(w * h) as usize {
        let src = [bgra[p * 4 + 2], bgra[p * 4 + 1], bgra[p * 4]];
        for c in 0..3 {
            let d = (i32::from(src[c]) - i32::from(out[p * 4 + c])).abs();
            worst[c] = worst[c].max(d);
            total += i64::from(d);
        }
        assert_eq!(out[p * 4 + 3], 255);
    }
    (worst, total as f64 / f64::from(w * h * 3))
}

#[test]
fn bgra_i420_round_trip_within_2_levels() {
    // The conversions are bit-exact with libyuv, so the round trip has libyuv's error: every
    // grey comes back within 2 levels, and colours within 2 levels on average. Per pixel,
    // libyuv's BT.601 limited-range round trip loses up to 3 levels of red and 5 of blue on
    // some colours (its blue coefficient is capped at 128/64 instead of 2.018 × 64/64, and
    // chroma is rounded to 8 bits); those bounds are asserted as they are.
    let greys: Vec<[u8; 3]> = (0..=255).map(|l| [l, l, l]).collect();
    let (worst, mean) = round_trip(&greys);
    assert!(worst.iter().all(|&d| d <= 2), "greys: {worst:?}");
    assert!(mean < 1.0, "greys: mean difference {mean}");

    // Colours of screen content (no channel more than 32 from the others).
    let mut rng = Lcg(7);
    let muted: Vec<[u8; 3]> = (0..4096)
        .map(|_| {
            let base = 32 + rng.next_u8() % 160;
            [0, 0, 0].map(|_: u8| base + rng.next_u8() % 32)
        })
        .collect();
    let (worst, mean) = round_trip(&muted);
    assert!(
        worst[0] <= 2 && worst[1] <= 2 && worst[2] <= 3,
        "muted colours: {worst:?}"
    );
    assert!(mean < 1.0, "muted colours: mean difference {mean}");

    // Any colour.
    let any: Vec<[u8; 3]> = (0..8192)
        .map(|_| [rng.next_u8(), rng.next_u8(), rng.next_u8()])
        .collect();
    let (worst, mean) = round_trip(&any);
    assert!(
        worst[0] <= 3 && worst[1] <= 2 && worst[2] <= 5,
        "any colour: {worst:?}"
    );
    assert!(mean < 2.0, "mean difference {mean}");
}

#[test]
fn bgra_to_i420_known_colours() {
    // (r, g, b) -> (y, u, v), as libyuv's ARGBToI420 computes them.
    let cases = [
        ((255, 0, 0), (82, 90, 239)),
        ((0, 255, 0), (144, 54, 34)),
        ((0, 0, 255), (41, 239, 110)),
        ((128, 128, 128), (126, 128, 128)),
        ((0, 0, 0), (16, 128, 128)),
        ((255, 255, 255), (235, 128, 128)),
    ];
    for ((r, g, b), (y, u, v)) in cases {
        let frame = VideoFrame::bgra(2, 2, 0, [b, g, r, 255].repeat(4));
        let out = bgra_to_i420(&frame).unwrap();
        let (py, pu, pv, _) = i420_planes(&out);
        assert_eq!((py[0], pu[0], pv[0]), (y, u, v), "rgb {r},{g},{b}");
        assert!(py.iter().all(|&s| s == y));
    }
}

#[test]
fn i420_to_rgba_known_colours() {
    // (y, u, v) -> (r, g, b), as libyuv's I420ToABGR computes them.
    let cases = [
        ((82, 90, 240), (255, 1, 1)),
        ((144, 54, 34), (0, 254, 1)),
        ((41, 240, 110), (0, 0, 253)),
        ((126, 128, 128), (128, 128, 128)),
        ((16, 128, 128), (0, 0, 0)),
        ((235, 128, 128), (255, 255, 255)),
        ((128, 128, 128), (130, 130, 130)),
    ];
    for ((y, u, v), (r, g, b)) in cases {
        let out = i420_to_rgba(&solid_i420(2, 2, y, u, v)).unwrap();
        let (px, _) = packed(&out);
        assert_eq!(&px[..4], &[r, g, b, 255], "yuv {y},{u},{v}");
    }
}

#[test]
fn conversions_handle_odd_sizes_and_padded_strides() {
    // 5x3 BGRA with 4 bytes of padding per row.
    let (w, h, stride) = (5u32, 3u32, 24u32);
    let mut data = vec![0u8; (stride * h) as usize];
    for row in 0..h {
        for col in 0..w {
            let i = (row * stride + col * 4) as usize;
            data[i..i + 4].copy_from_slice(&[0, 0, 255, 255]);
        }
    }
    let frame = VideoFrame {
        width: w,
        height: h,
        timestamp_us: 0,
        data: FrameData::Bgra {
            data: data.into(),
            stride,
        },
    };
    let i420 = bgra_to_i420(&frame).unwrap();
    i420.validate().unwrap();
    let (y, u, v, strides) = i420_planes(&i420);
    assert_eq!(strides, [5, 3, 3]);
    assert_eq!((y.len(), u.len(), v.len()), (15, 6, 6));
    assert!(y.iter().all(|&s| s == 82));
    assert!(v.iter().all(|&s| s == 239));
    let rgba = i420_to_rgba(&i420).unwrap();
    let (px, _) = packed(&rgba);
    assert_eq!(px.len(), 60);
    // libyuv: I420ToABGR(82, 90, 239) = (254, 1, 1).
    assert!(px.chunks(4).all(|p| p == [254, 1, 1, 255]));
}

#[test]
fn nv12_to_i420_deinterleaves_chroma() {
    let (w, h) = (4u32, 2u32);
    let y: Vec<u8> = (0..8).collect();
    let uv = vec![10, 20, 11, 21];
    let out = nv12_to_i420(&VideoFrame::nv12(w, h, 5, y.clone(), uv)).unwrap();
    let (py, pu, pv, strides) = i420_planes(&out);
    assert_eq!(py, &y[..]);
    assert_eq!(pu, &[10, 11]);
    assert_eq!(pv, &[20, 21]);
    assert_eq!(strides, [4, 2, 2]);
    assert_eq!(out.timestamp_us, 5);
}

#[test]
fn any_format_converts_to_i420_and_rgba() {
    let red_rgba = VideoFrame::rgba(2, 2, 0, [255, 0, 0, 255].repeat(4));
    let i420 = to_i420(&red_rgba).unwrap();
    let (y, u, v, _) = i420_planes(&i420);
    assert_eq!((y[0], u[0], v[0]), (82, 90, 239));
    let back = to_rgba(&VideoFrame::bgra(1, 1, 0, vec![1, 2, 3, 4])).unwrap();
    assert_eq!(packed(&back).0, &[3, 2, 1, 4]);
    let same = to_rgba(&red_rgba).unwrap();
    assert_eq!(same, red_rgba);
}

#[test]
fn malformed_frames_are_errors_not_panics() {
    let short = VideoFrame {
        width: 4,
        height: 4,
        timestamp_us: 0,
        data: FrameData::Bgra {
            data: vec![0u8; 10].into(),
            stride: 16,
        },
    };
    assert!(matches!(
        bgra_to_i420(&short),
        Err(FrameError::PlaneTooSmall { .. })
    ));
    let empty = VideoFrame::i420(0, 0, 0, vec![], vec![], vec![]);
    assert!(matches!(
        i420_to_rgba(&empty),
        Err(FrameError::Empty { .. })
    ));
    let wrong = VideoFrame::rgba(1, 1, 0, vec![0; 4]);
    assert!(matches!(
        nv12_to_i420(&wrong),
        Err(FrameError::WrongFormat {
            expected: PixelFormat::Nv12,
            ..
        })
    ));
    let bad_stride = VideoFrame {
        width: 4,
        height: 2,
        timestamp_us: 0,
        data: FrameData::I420 {
            y: vec![0; 8].into(),
            u: vec![0; 2].into(),
            v: vec![0; 2].into(),
            strides: [2, 2, 2],
        },
    };
    assert!(bad_stride.validate().is_err());
    // A malformed frame passes through the scaler unchanged rather than panicking.
    assert_eq!(area_downscale(&short, 2, 2), short);
}

#[test]
fn area_downscale_keeps_aspect_and_even_dims() {
    let cases = [
        ((1920, 1080), (640, 640), (640, 360)),
        ((1366, 768), (300, 300), (300, 168)),
        ((1001, 3001), (320, 320), (106, 320)),
        ((3840, 2160), (1280, 720), (1280, 720)),
        ((7, 5), (3, 3), (2, 2)),
    ];
    for ((w, h), (mw, mh), (ew, eh)) in cases {
        let frame = solid_i420(w, h, 100, 60, 200);
        let out = area_downscale(&frame, mw, mh);
        assert_eq!((out.width, out.height), (ew, eh), "{w}x{h} into {mw}x{mh}");
        assert!(out.width.is_multiple_of(2) && out.height.is_multiple_of(2));
        assert!(out.width <= mw && out.height <= mh);
        out.validate().unwrap();
        let (y, u, v, _) = i420_planes(&out);
        assert!(y.iter().all(|&s| s == 100));
        assert!(u.iter().all(|&s| s == 60) && v.iter().all(|&s| s == 200));
    }
    // A frame that fits is returned as it is.
    let small = solid_i420(320, 180, 1, 2, 3);
    assert_eq!(area_downscale(&small, 640, 360), small);
    // Packed frames stay packed; NV12 becomes I420.
    let rgba = area_downscale(&VideoFrame::rgba(8, 4, 0, [9, 8, 7, 6].repeat(32)), 4, 4);
    assert_eq!(
        (rgba.width, rgba.height, rgba.format()),
        (4, 2, PixelFormat::Rgba)
    );
    assert!(packed(&rgba).0.chunks(4).all(|p| p == [9, 8, 7, 6]));
    let nv12 = VideoFrame::nv12(8, 4, 0, vec![50; 32], [70, 80].repeat(8));
    let out = area_downscale(&nv12, 4, 4);
    assert_eq!(
        (out.width, out.height, out.format()),
        (4, 2, PixelFormat::I420)
    );
}

#[test]
fn area_downscale_averages_pixels() {
    // Alternating 0/255 columns average to the middle.
    let w = 8u32;
    let y: Vec<u8> = (0..w * 2)
        .map(|i| if i % 2 == 0 { 0 } else { 254 })
        .collect();
    let frame = VideoFrame::i420(w, 2, 0, y, vec![128; 4], vec![128; 4]);
    let out = area_downscale(&frame, 4, 2);
    let (py, _, _, _) = i420_planes(&out);
    assert!(py.iter().all(|&s| s == 127), "{py:?}");
}

/// A 5x5 box blur over an RGBA frame, standing in for lossy coding.
fn blur(frame: &VideoFrame) -> VideoFrame {
    let rgba = to_rgba(frame).unwrap();
    let (src, stride) = packed(&rgba);
    let (w, h) = (rgba.width as i64, rgba.height as i64);
    let mut out = vec![0u8; (w * h * 4) as usize];
    for y in 0..h {
        for x in 0..w {
            for c in 0..4 {
                let (mut sum, mut n) = (0u32, 0u32);
                for dy in -2..=2 {
                    for dx in -2..=2 {
                        let (sx, sy) = (x + dx, y + dy);
                        if sx >= 0 && sy >= 0 && sx < w && sy < h {
                            sum += u32::from(src[(sy * stride as i64 + sx * 4 + c) as usize]);
                            n += 1;
                        }
                    }
                }
                out[((y * w + x) * 4 + c) as usize] = (sum / n) as u8;
            }
        }
    }
    VideoFrame::rgba(rgba.width, rgba.height, rgba.timestamp_us, out)
}

#[test]
fn pattern_counter_survives_blur_and_downscale() {
    let pattern = TestPattern::new(1280, 720);
    for n in [0u32, 1, 2, 29, 30, 255, 1000, 4097, 65_535] {
        let frame = pattern.frame(n);
        assert_eq!((frame.width, frame.height), (1280, 720));
        frame.validate().unwrap();
        assert_eq!(read_counter(&frame), Some(n), "clean frame {n}");
        let degraded = area_downscale(&blur(&area_downscale(&frame, 480, 270)), 240, 136);
        let got = read_counter(&degraded).expect("counter readable after blur and downscale");
        assert!(got.abs_diff(n) <= 1, "frame {n} read back as {got}");
    }
    // The bars move from frame to frame.
    assert_ne!(pattern.frame(0), pattern.frame(1));
    // A frame without the pattern has no counter.
    assert_eq!(read_counter(&solid_i420(64, 64, 16, 128, 128)), None);
    assert_eq!(read_counter(&solid_i420(64, 64, 235, 128, 128)), None);
    // Odd sizes work too.
    let odd = TestPattern::new(333, 201).frame(77);
    odd.validate().unwrap();
    assert_eq!(read_counter(&odd), Some(77));
}
