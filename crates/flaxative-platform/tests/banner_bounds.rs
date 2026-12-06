//! Hostile banner files (hostile-server review of member cosmetics, finding 1; nits 8 and 9):
//! a banner is a WebP of at most 640 x 128, read from its header before any pixel is decoded;
//! a still is the first frame only; an animation has at most 150 frames, each shown at least
//! 20 ms; everything else is refused for good. The ordinary loader's animation decoders check
//! the size of the frames before decoding any (avatars, emoji).
//!
//! Every file here is built in the test, a few hundred bytes declaring a huge canvas where that
//! is the attack. Every server is local (wiremock); nothing names the live instance.

use std::io::Cursor;
use std::time::Duration;

use flaxative_platform::images::{
    DEFAULT_MAX_MEM_BYTES, ImageCache, ImageCacheError, NAMEPLATE_MAX_FRAMES, NAMEPLATE_MAX_HEIGHT,
    NAMEPLATE_MAX_WIDTH, NAMEPLATE_MIN_FRAME_DELAY,
};
use flaxative_platform::media_source::MediaHttp;
use flaxative_ui::images::{ImageLoader, LoadedImage, RestrictedBytes, RestrictedKind};
use fluxer_devserver::images::animated_webp;
use image::{ImageFormat, Rgba, RgbaImage};
use url::Url;
use wiremock::matchers::{method, path};
use wiremock::{Mock, MockServer, ResponseTemplate};

fn picture(width: u32, height: u32, shade: u8) -> RgbaImage {
    RgbaImage::from_pixel(width, height, Rgba([shade, 40, 90, 255]))
}

fn encoded(image: &RgbaImage, format: ImageFormat) -> Vec<u8> {
    let mut bytes = Cursor::new(Vec::new());
    image.write_to(&mut bytes, format).expect("encode");
    bytes.into_inner()
}

/// An animated WebP of `count` frames of `width` x `height`, each `delay_ms`.
fn animation(width: u32, height: u32, count: u8, delay_ms: u32) -> Vec<u8> {
    let frames: Vec<RgbaImage> = (0..count)
        .map(|index| picture(width, height, index.wrapping_mul(37)))
        .collect();
    animated_webp(&frames, delay_ms).expect("animated webp")
}

/// `file` (a VP8X WebP) with its canvas declared as `width` x `height`: the frames stay as they
/// are, so the file is a few hundred bytes whatever the canvas.
fn with_canvas(mut file: Vec<u8>, width: u32, height: u32) -> Vec<u8> {
    assert_eq!(&file[12..16], b"VP8X");
    let [w0, w1, w2, _] = (width - 1).to_le_bytes();
    let [h0, h1, h2, _] = (height - 1).to_le_bytes();
    file[24..30].copy_from_slice(&[w0, w1, w2, h0, h1, h2]);
    file
}

async fn serve(server: &MockServer, route: &str, body: Vec<u8>, times: u64) {
    Mock::given(method("GET"))
        .and(path(route))
        .respond_with(ResponseTemplate::new(200).set_body_raw(body, "image/webp"))
        .expect(times)
        .mount(server)
        .await;
}

fn url(server: &MockServer, route: &str) -> Url {
    Url::parse(&format!("{}{route}", server.uri())).expect("url")
}

fn cache_for(dir: &tempfile::TempDir, media: &MockServer) -> (ImageCache, MediaHttp) {
    let http = MediaHttp::new();
    let cache = ImageCache::with_http(dir.path(), DEFAULT_MAX_MEM_BYTES, &http);
    http.set_media_hosts([&url(media, "/media/")]);
    (cache, http)
}

/// What a decoded image is, without its pixels.
fn kind_of(image: &LoadedImage) -> String {
    match image {
        LoadedImage::Still(still) => format!("a still of {:?}", still.dimensions()),
        LoadedImage::Animated(frames) => format!("{} frames", frames.len()),
        LoadedImage::Svg(_) => "an SVG".to_owned(),
    }
}

async fn banner(
    cache: &ImageCache,
    media: &MockServer,
    route: &str,
    kind: RestrictedKind,
) -> Result<LoadedImage, ImageCacheError> {
    match cache.get_restricted(&url(media, route), kind).await? {
        RestrictedBytes::Image(image) => Ok(image),
        RestrictedBytes::Font(_) => panic!("a font for a banner"),
    }
}

#[test]
fn the_bounds_are_the_servers() {
    assert_eq!((NAMEPLATE_MAX_WIDTH, NAMEPLATE_MAX_HEIGHT), (640, 128));
    assert_eq!(NAMEPLATE_MAX_FRAMES, 150);
    assert_eq!(NAMEPLATE_MIN_FRAME_DELAY, Duration::from_millis(20));
}

#[tokio::test]
async fn a_banner_canvas_over_640_by_128_is_refused_from_its_header() {
    let media = MockServer::start().await;
    let cases = [
        // The review's attack: a lossless animation declaring 16384 x 16384.
        (
            "/media/nameplates/1/a_huge.webp",
            with_canvas(animation(1, 1, 2, 100), 16384, 16384),
            RestrictedKind::NameplateAnimated,
        ),
        // A solid-colour still of 2048 x 2048: a few hundred bytes, 16 MiB decoded.
        (
            "/media/nameplates/1/huge.webp",
            encoded(&picture(2048, 2048, 1), ImageFormat::WebP),
            RestrictedKind::NameplateStill,
        ),
        // Twice the stored size, a real animation: the old decoder took it.
        (
            "/media/nameplates/2/a_double.webp",
            with_canvas(animation(640, 128, 2, 100), 1280, 256),
            RestrictedKind::NameplateAnimated,
        ),
        // One pixel too wide, too tall.
        (
            "/media/nameplates/3/wide.webp",
            encoded(&picture(641, 128, 1), ImageFormat::WebP),
            RestrictedKind::NameplateStill,
        ),
        (
            "/media/nameplates/3/tall.webp",
            encoded(&picture(640, 129, 1), ImageFormat::WebP),
            RestrictedKind::NameplateStill,
        ),
    ];
    for (route, body, _) in &cases {
        // Once: a refusal is final in the UI, and the loader keeps nothing on disk.
        serve(&media, route, body.clone(), 1).await;
    }
    let dir = tempfile::tempdir().expect("temp dir");
    let (cache, _http) = cache_for(&dir, &media);
    for (route, body, kind) in cases {
        assert!(body.len() < 64 * 1024, "{route} is a small file");
        let result = banner(&cache, &media, route, kind).await;
        assert!(
            matches!(result, Err(ImageCacheError::BannerTooLarge { .. })),
            "{route}: {:?}",
            result.as_ref().map(kind_of)
        );
        assert!(
            result.as_ref().is_err_and(ImageCacheError::is_final),
            "{route}: a refusal that can never succeed"
        );
    }
    assert!(!dir.path().join("images").exists(), "nothing was kept");
}

#[tokio::test]
async fn a_banner_must_be_webp() {
    let media = MockServer::start().await;
    let png = encoded(&picture(640, 128, 1), ImageFormat::Png);
    let gif = encoded(&picture(64, 16, 1), ImageFormat::Gif);
    serve(&media, "/media/nameplates/4/png.webp", png, 1).await;
    serve(&media, "/media/nameplates/4/gif.webp", gif, 1).await;
    let dir = tempfile::tempdir().expect("temp dir");
    let (cache, _http) = cache_for(&dir, &media);
    for route in [
        "/media/nameplates/4/png.webp",
        "/media/nameplates/4/gif.webp",
    ] {
        let result = banner(&cache, &media, route, RestrictedKind::NameplateStill).await;
        assert!(
            matches!(result, Err(ImageCacheError::NotABanner)),
            "{route}: {:?}",
            result.as_ref().map(kind_of)
        );
        assert!(result.is_err_and(|error| error.is_final()));
    }
}

#[tokio::test]
async fn a_still_banner_answered_with_an_animation_is_its_first_frame() {
    let media = MockServer::start().await;
    serve(
        &media,
        "/media/nameplates/5/still.webp",
        animation(640, 128, 3, 100),
        1,
    )
    .await;
    let dir = tempfile::tempdir().expect("temp dir");
    let (cache, _http) = cache_for(&dir, &media);
    let image = banner(
        &cache,
        &media,
        "/media/nameplates/5/still.webp",
        RestrictedKind::NameplateStill,
    )
    .await
    .expect("a still");
    let LoadedImage::Still(still) = image else {
        panic!("a still URL gives a still, not {}", kind_of(&image));
    };
    assert_eq!(still.dimensions(), (640, 128));
    // The first frame (shade 0).
    assert_eq!(still.get_pixel(0, 0), &Rgba([0, 40, 90, 255]));
}

#[tokio::test]
async fn a_banner_animation_over_150_frames_is_its_first_frame() {
    let media = MockServer::start().await;
    let frames = u8::try_from(NAMEPLATE_MAX_FRAMES + 1).expect("fits");
    serve(
        &media,
        "/media/nameplates/6/a_long.webp",
        animation(64, 16, frames, 100),
        1,
    )
    .await;
    serve(
        &media,
        "/media/nameplates/6/a_max.webp",
        animation(64, 16, frames - 1, 100),
        1,
    )
    .await;
    let dir = tempfile::tempdir().expect("temp dir");
    let (cache, _http) = cache_for(&dir, &media);
    let long = banner(
        &cache,
        &media,
        "/media/nameplates/6/a_long.webp",
        RestrictedKind::NameplateAnimated,
    )
    .await
    .expect("a picture");
    assert!(matches!(long, LoadedImage::Still(_)), "{}", kind_of(&long));
    let max = banner(
        &cache,
        &media,
        "/media/nameplates/6/a_max.webp",
        RestrictedKind::NameplateAnimated,
    )
    .await
    .expect("an animation");
    let LoadedImage::Animated(max) = max else {
        panic!("150 frames animate");
    };
    assert_eq!(max.len(), NAMEPLATE_MAX_FRAMES);
}

#[tokio::test]
async fn banner_frames_last_at_least_20_ms() {
    let media = MockServer::start().await;
    serve(
        &media,
        "/media/nameplates/7/a_fast.webp",
        animation(64, 16, 3, 11),
        1,
    )
    .await;
    let dir = tempfile::tempdir().expect("temp dir");
    let (cache, _http) = cache_for(&dir, &media);
    let LoadedImage::Animated(frames) = banner(
        &cache,
        &media,
        "/media/nameplates/7/a_fast.webp",
        RestrictedKind::NameplateAnimated,
    )
    .await
    .expect("an animation") else {
        panic!("an animation");
    };
    assert!(
        frames
            .iter()
            .all(|frame| frame.delay >= NAMEPLATE_MIN_FRAME_DELAY),
        "{:?}",
        frames.iter().map(|frame| frame.delay).collect::<Vec<_>>()
    );
}

#[tokio::test]
async fn an_undecodable_banner_is_refused_for_good() {
    let media = MockServer::start().await;
    let mut broken = encoded(&picture(640, 128, 1), ImageFormat::WebP);
    let keep = broken.len() / 2;
    broken.truncate(keep);
    serve(&media, "/media/nameplates/8/broken.webp", broken, 1).await;
    let dir = tempfile::tempdir().expect("temp dir");
    let (cache, _http) = cache_for(&dir, &media);
    let loader: &dyn ImageLoader = &cache;
    let result = loader
        .load_restricted(
            url(&media, "/media/nameplates/8/broken.webp"),
            RestrictedKind::NameplateStill,
        )
        .await;
    let error = result.expect_err("broken");
    assert!(error.is_refused(), "{error:?}");
}

#[tokio::test]
async fn a_network_failure_is_not_final() {
    let media = MockServer::start().await;
    Mock::given(method("GET"))
        .and(path("/media/nameplates/9/gone.webp"))
        .respond_with(ResponseTemplate::new(503))
        .mount(&media)
        .await;
    let dir = tempfile::tempdir().expect("temp dir");
    let (cache, _http) = cache_for(&dir, &media);
    let loader: &dyn ImageLoader = &cache;
    let error = loader
        .load_restricted(
            url(&media, "/media/nameplates/9/gone.webp"),
            RestrictedKind::NameplateStill,
        )
        .await
        .expect_err("503");
    assert!(!error.is_refused(), "{error:?}");
}

/// The ordinary loader: an animation whose frames are over the limit gives its first frame
/// through the bounded still decoder (here a picture loaded as the server named it, whose kind
/// allows 4096); as an avatar, whose kind allows 1024, the same canvas is refused from its
/// header, for good (cosmetics re-check 3, finding 1).
#[tokio::test]
async fn ordinary_animations_are_bounded_before_their_frames_decode() {
    let media = MockServer::start().await;
    // 4096 x 4096 x 4 = 64 MiB a frame, over the 48 MiB of an animation: a still.
    let big = with_canvas(animation(1, 1, 2, 100), 4096, 4096);
    serve(&media, "/attachments/1/2/a_big.webp", big.clone(), 1).await;
    serve(&media, "/avatars/1/a_big.webp", big, 1).await;
    let dir = tempfile::tempdir().expect("temp dir");
    let (cache, _http) = cache_for(&dir, &media);
    let image = cache
        .get(&url(&media, "/attachments/1/2/a_big.webp"))
        .await
        .expect("a still");
    assert!(
        matches!(image, LoadedImage::Still(_)),
        "{}",
        kind_of(&image)
    );
    let refused = cache
        .get(&url(&media, "/avatars/1/a_big.webp"))
        .await
        .expect_err("over an avatar's canvas");
    assert!(
        matches!(
            refused,
            flaxative_platform::images::ImageCacheError::CanvasTooLarge {
                width: 4096,
                height: 4096,
                max_edge: 1024
            }
        ) && refused.is_final(),
        "{refused:?}"
    );
}

/// Cosmetics re-check, finding 8: hover animations are decoded one at a time, and one whose
/// hover has moved on (a newer animation was asked for since) is skipped before its decode,
/// not final, so it is decoded if it is asked for again.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn an_animation_the_hover_left_is_not_decoded() {
    let media = MockServer::start().await;
    let slow = "/media/nameplates/1/a_slow.webp";
    let fast = "/media/nameplates/2/a_fast.webp";
    Mock::given(method("GET"))
        .and(path(slow))
        .respond_with(
            ResponseTemplate::new(200)
                .set_body_raw(animation(64, 16, 3, 100), "image/webp")
                .set_delay(Duration::from_millis(400)),
        )
        .mount(&media)
        .await;
    Mock::given(method("GET"))
        .and(path(fast))
        .respond_with(
            ResponseTemplate::new(200).set_body_raw(animation(64, 16, 3, 100), "image/webp"),
        )
        .mount(&media)
        .await;
    let dir = tempfile::tempdir().expect("temp dir");
    let (cache, _http) = cache_for(&dir, &media);
    // The pointer rests on the first row, then moves to the second before the first arrives.
    let first = tokio::spawn({
        let cache = cache.clone();
        let url = url(&media, slow);
        async move {
            cache
                .get_restricted(&url, RestrictedKind::NameplateAnimated)
                .await
        }
    });
    tokio::time::sleep(Duration::from_millis(50)).await;
    let second = banner(&cache, &media, fast, RestrictedKind::NameplateAnimated)
        .await
        .expect("the hovered row's animation");
    assert_eq!(kind_of(&second), "3 frames");
    let first = first.await.expect("task");
    let skipped = first.expect_err("the row the hover left");
    assert!(
        matches!(skipped, ImageCacheError::Superseded),
        "{skipped:?}"
    );
    assert!(!skipped.is_final(), "asked again, it is decoded");
    assert_eq!(cache.banner_animations_decoded(), 1);
    // Asked again (the pointer came back): decoded.
    let again = banner(&cache, &media, slow, RestrictedKind::NameplateAnimated)
        .await
        .expect("decoded when asked again");
    assert_eq!(kind_of(&again), "3 frames");
    assert_eq!(cache.banner_animations_decoded(), 2);
}
