//! Real encoders' WebP files still decode once the loader checks every size in a WebP before
//! any decoder runs (cosmetics re-check, finding 1): lossy, lossless, with alpha, animated,
//! with frames smaller than the canvas at an offset. The fixtures are libwebp's (ffmpeg's
//! `libwebp` and `libwebp_anim`, libvips through the media proxy's settings) and the `image`
//! crate's; the hostile files are in `decode_peak_alloc.rs` and in `webp_shape`'s own tests.
//!
//! `fixtures/media/webp` was made with ffmpeg 7 and libwebp:
//! - `lossy.webp`: `ffmpeg -f lavfi -i testsrc=size=64x32:rate=1 -frames:v 1 -c:v libwebp
//!   -lossless 0 -q:v 60 -pix_fmt yuv420p lossy.webp`;
//! - `animated_alpha.webp` and `animated_lossless.webp`: `ffmpeg -filter_complex
//!   "color=c=black@0.0:size=96x32:rate=10,format=rgba[bg];color=c=red@0.8:size=16x16:rate=10,
//!   format=rgba[fg];[bg][fg]overlay=x='t*200':y=8:format=auto" -frames:v 4 -c:v libwebp_anim
//!   -loop 0`, with `-lossless 0 -q:v 60 -pix_fmt yuva420p` and `-lossless 1`.

use std::io::Cursor;

use flaxative_platform::images::{
    DEFAULT_MAX_MEM_BYTES, ImageCache, MAX_CONCURRENT_DECODES, decode_server_bytes,
    peak_concurrent_decodes, thumbnail,
};
use flaxative_platform::media_source::MediaHttp;
use flaxative_ui::images::{LoadedImage, RestrictedBytes, RestrictedKind};
use fluxer_devserver::images::animated_webp;
use image::{ImageFormat, Rgba, RgbaImage};
use url::Url;
use wiremock::matchers::{method, path};
use wiremock::{Mock, MockServer, ResponseTemplate};

const FIXTURES: &str = concat!(env!("CARGO_MANIFEST_DIR"), "/../../fixtures/media");

fn fixture(name: &str) -> Vec<u8> {
    std::fs::read(format!("{FIXTURES}/{name}")).unwrap_or_else(|_| panic!("the fixture {name}"))
}

fn lossless_still() -> Vec<u8> {
    let mut bytes = Cursor::new(Vec::new());
    RgbaImage::from_pixel(48, 16, Rgba([10, 200, 30, 128]))
        .write_to(&mut bytes, ImageFormat::WebP)
        .expect("encode");
    bytes.into_inner()
}

fn lossless_animation() -> Vec<u8> {
    let frames: Vec<RgbaImage> = (0..3u8)
        .map(|index| RgbaImage::from_pixel(40, 20, Rgba([index * 60, 40, 90, 255])))
        .collect();
    animated_webp(&frames, 100).expect("animated webp")
}

/// What a decoded image is, without its pixels.
fn shape(image: &LoadedImage) -> String {
    match image {
        LoadedImage::Still(still) => format!("still {:?}", still.dimensions()),
        LoadedImage::Animated(frames) => {
            format!(
                "{} frames of {:?}",
                frames.len(),
                frames[0].image.dimensions()
            )
        }
        LoadedImage::Svg(_) => "svg".to_owned(),
    }
}

#[tokio::test]
async fn real_encoders_webp_files_decode_on_every_path() {
    // (name, body, what the ordinary loader makes of it, a banner)
    let cases: Vec<(&str, Vec<u8>, &str, bool)> = vec![
        // Simple lossy (VP8), no alpha.
        ("lossy", fixture("webp/lossy.webp"), "still (64, 32)", true),
        // Simple lossless (VP8L).
        ("lossless", lossless_still(), "still (48, 16)", true),
        (
            "palette_lossless",
            fixture("transparent/palette_lossless.webp"),
            "still (400, 300)",
            false,
        ),
        // Extended still: ALPH + VP8.
        (
            "rgba_proxy",
            fixture("transparent/rgba_proxy.webp"),
            "still (800, 600)",
            false,
        ),
        // Animated lossy with alpha (ALPH + VP8 in each frame), 16 x 16 frames at offsets in a
        // 96 x 32 canvas.
        (
            "animated_alpha",
            fixture("webp/animated_alpha.webp"),
            "4 frames of (96, 32)",
            true,
        ),
        // Animated lossless, sub-frames at offsets.
        (
            "animated_lossless",
            fixture("webp/animated_lossless.webp"),
            "4 frames of (96, 32)",
            true,
        ),
        (
            "animated_lossless_whole",
            lossless_animation(),
            "3 frames of (40, 20)",
            true,
        ),
        // The sample banner (animated lossy, libwebp).
        (
            "nameplate_sample",
            fixture("nameplate_sample.webp"),
            "3 frames of (640, 128)",
            true,
        ),
    ];
    let media = MockServer::start().await;
    for (name, body, ..) in &cases {
        for route in [
            format!("/media/attachments/1/2/{name}.webp"),
            format!("/media/nameplates/1/{name}.webp"),
        ] {
            Mock::given(method("GET"))
                .and(path(route.as_str()))
                .respond_with(ResponseTemplate::new(200).set_body_raw(body.clone(), "image/webp"))
                .mount(&media)
                .await;
        }
    }
    let dir = tempfile::tempdir().expect("temp dir");
    let http = MediaHttp::new();
    http.set_media_hosts([&Url::parse(&format!("{}/media/", media.uri())).expect("url")]);
    let cache = ImageCache::with_http(dir.path(), DEFAULT_MAX_MEM_BYTES, &http);
    for (name, body, ordinary, banner) in &cases {
        // Loaded as the server named it (an attachment's file): some are 800 x 600, more than an
        // emoji's or an avatar's canvas.
        let target = Url::parse(&format!(
            "{}/media/attachments/1/2/{name}.webp",
            media.uri()
        ))
        .expect("url");
        let image = cache
            .get(&target)
            .await
            .unwrap_or_else(|error| panic!("{name} does not decode: {error}"));
        assert_eq!(shape(&image), *ordinary, "{name}");
        let preview = thumbnail(body, (16, 16))
            .unwrap_or_else(|error| panic!("{name} has no thumbnail: {error}"));
        assert!(preview.width() > 0, "{name}");
        if !banner {
            continue;
        }
        let target =
            Url::parse(&format!("{}/media/nameplates/1/{name}.webp", media.uri())).expect("url");
        for kind in [
            RestrictedKind::NameplateStill,
            RestrictedKind::NameplateAnimated,
        ] {
            let loaded = cache
                .get_restricted(&target, kind)
                .await
                .unwrap_or_else(|error| panic!("{name} as {kind:?} does not decode: {error}"));
            let RestrictedBytes::Image(image) = loaded else {
                panic!("{name}: a font for a banner");
            };
            let expected = if kind == RestrictedKind::NameplateStill {
                let canvas = ordinary
                    .rsplit_once(" of ")
                    .map_or(*ordinary, |(_, size)| size);
                if canvas.starts_with("still") {
                    canvas.to_owned()
                } else {
                    format!("still {canvas}")
                }
            } else {
                (*ordinary).to_owned()
            };
            assert_eq!(shape(&image), expected, "{name} as {kind:?}");
        }
    }
}

/// Sets the RIFF size of `file`.
fn with_riff_size(mut file: Vec<u8>, size: u32) -> Vec<u8> {
    file[4..8].copy_from_slice(&size.to_le_bytes());
    file
}

/// `file` with `chunk` appended after its RIFF end and the RIFF size grown to cover it.
fn append_in_riff(mut file: Vec<u8>, chunk: &[u8]) -> Vec<u8> {
    file.extend_from_slice(chunk);
    let size = u32::try_from(file.len() - 8).expect("size");
    with_riff_size(file, size)
}

/// The decisions on files the walk refused although the decoder reads them (cosmetics
/// re-check 2, nit 8), on real encoders' files: each now decodes on every path, as the patched
/// decoder reads it.
#[test]
fn files_the_decoder_reads_are_not_refused_by_the_walk() {
    // A simple lossy file whose RIFF size is wrong (larger than the file, or too small, as
    // some streaming writers leave it): the decoder ignores it; the walk reads the one chunk.
    let lossy = fixture("webp/lossy.webp");
    // A last EXIF chunk whose size runs past the RIFF end: the decoder keeps it up to the end.
    let mut overrunning_exif = b"EXIF".to_vec();
    overrunning_exif.extend_from_slice(&4096u32.to_le_bytes());
    overrunning_exif.extend_from_slice(b"Exif\0\0II*\0");
    // An ANMF whose sub-chunk after the bitstream runs past the ANMF: the decoder never reads
    // it. In `animated_lossless.webp` the first ANMF is at 44 (size 0x28); an XMP sub-chunk of
    // 1000 bytes is added in its last 8 bytes.
    let mut frame_extra = fixture("webp/animated_lossless.webp");
    assert_eq!(&frame_extra[44..48], b"ANMF");
    let anmf_end = 52 + 0x28;
    frame_extra.splice(anmf_end..anmf_end, b"XMP \xe8\x03\0\0".iter().copied());
    frame_extra[48..52].copy_from_slice(&(0x28u32 + 8).to_le_bytes());
    let riff = u32::try_from(frame_extra.len() - 8).expect("size");
    let frame_extra = with_riff_size(frame_extra, riff);
    // Bytes after the RIFF end: not part of the file, not handed to the decoder.
    let mut trailing = fixture("webp/animated_alpha.webp");
    trailing.extend_from_slice(b"VP8 \x40\0\0\0trailing junk after the RIFF end");
    let cases = [
        (
            "riff_too_large",
            with_riff_size(lossy.clone(), 1_000_000),
            "still (64, 32)",
        ),
        (
            "riff_zero",
            with_riff_size(lossy.clone(), 0),
            "still (64, 32)",
        ),
        (
            "exif_overrun",
            append_in_riff(fixture("webp/animated_alpha.webp"), &overrunning_exif),
            "4 frames of (96, 32)",
        ),
        ("frame_extra", frame_extra, "4 frames of (96, 32)"),
        ("trailing", trailing, "4 frames of (96, 32)"),
    ];
    for (name, body, expected) in &cases {
        let image = decode_server_bytes(body, None)
            .unwrap_or_else(|error| panic!("{name} does not decode: {error}"));
        assert_eq!(shape(&image), *expected, "{name}");
        thumbnail(body, (16, 16)).unwrap_or_else(|error| panic!("{name}: {error}"));
        for kind in [
            RestrictedKind::NameplateStill,
            RestrictedKind::NameplateAnimated,
        ] {
            decode_server_bytes(body, Some(kind))
                .unwrap_or_else(|error| panic!("{name} as {kind:?}: {error}"));
        }
    }
}

/// At most four decodes of server images run at once, however many loads ask.
#[test]
fn decodes_run_four_at_a_time() {
    let body = fixture("webp/animated_alpha.webp");
    std::thread::scope(|scope| {
        for _ in 0..16 {
            scope.spawn(|| {
                for _ in 0..20 {
                    decode_server_bytes(&body, None).expect("decodes");
                }
            });
        }
    });
    let peak = peak_concurrent_decodes();
    assert!(
        (1..=MAX_CONCURRENT_DECODES).contains(&peak),
        "{peak} decodes ran at once"
    );
}
