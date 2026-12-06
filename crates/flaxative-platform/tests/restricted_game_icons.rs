//! Restricted game icon loads (game icons client plan Task 5, spec §7.2; the covers of
//! #1523): `RestrictedKind::GameIcon` and `RestrictedKind::GameCover` load only from the media
//! hosts (refused before any request anywhere else, redirects included), are cut off while
//! streaming past [`GAME_ICON_MAX_BYTES`] (128 KiB), are WebP only, square and at most
//! [`GAME_ICON_MAX_EDGE`] (128) by their header before any pixel is decoded, give an
//! animation's first frame, and keep their own disk keys (`r:game-icon:`, `r:game-cover:`).
//! A refusal is final (`ImageError::refused`); a 404 is not for an icon, but is for a cover.
//!
//! Every server here is local (wiremock or a plain TCP listener on `127.0.0.1`); the icons are
//! the made-up fixtures of `fixtures/game-icons/`.

use std::io::Cursor;
use std::path::PathBuf;
use std::time::Duration;

use flaxative_platform::images::{
    DEFAULT_MAX_MEM_BYTES, GAME_ICON_MAX_BYTES, GAME_ICON_MAX_EDGE, IMAGE_CACHE_VERSION,
    ImageCache, ImageCacheError, decode_server_bytes,
};
use flaxative_platform::media_source::MediaHttp;
use flaxative_ui::images::{ImageLoader, LoadedImage, RestrictedBytes, RestrictedKind};
use fluxer_devserver::images::{animated_webp, game_icon_picture};
use image::{ImageFormat, RgbaImage};
use sha2::{Digest, Sha256};
use tokio::io::{AsyncReadExt, AsyncWriteExt};
use tokio::net::TcpListener;
use url::Url;
use wiremock::matchers::{method, path};
use wiremock::{Mock, MockServer, ResponseTemplate};

const ICON_PATH: &str = "/media/game-icons/steam/3f9c0a7d12e4b8a6.webp";

fn fixture(name: &str) -> Vec<u8> {
    let dir = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../../fixtures/game-icons");
    std::fs::read(dir.join(name)).expect("a fixture icon")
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
    Url::parse(&format!("{}{route}?size=32", server.uri())).expect("url")
}

/// A cache whose media host is `media`, with its disk tier under `dir`.
fn cache_for(dir: &tempfile::TempDir, media: &MockServer) -> ImageCache {
    let http = MediaHttp::new();
    let cache = ImageCache::with_http(dir.path(), DEFAULT_MAX_MEM_BYTES, &http);
    http.set_media_hosts([&Url::parse(&format!("{}/media/", media.uri())).expect("url")]);
    cache
}

fn still(found: RestrictedBytes) -> RgbaImage {
    match found {
        RestrictedBytes::Image(LoadedImage::Still(image)) => image,
        other => panic!("expected a still, got {other:?}"),
    }
}

async fn hits(server: &MockServer) -> usize {
    server.received_requests().await.unwrap_or_default().len()
}

/// A simple-format WebP whose VP8L header declares `width` x `height`, with a few bytes of
/// bitstream after it: nothing a decoder could draw.
fn vp8l_header_only(width: u32, height: u32) -> Vec<u8> {
    let bits = (width - 1) | ((height - 1) << 14);
    let mut payload = vec![0x2f];
    payload.extend_from_slice(&bits.to_le_bytes());
    payload.extend_from_slice(&[0; 11]);
    let mut file = b"RIFF".to_vec();
    let riff = 4 + 8 + payload.len();
    file.extend_from_slice(&u32::try_from(riff).expect("small").to_le_bytes());
    file.extend_from_slice(b"WEBP");
    file.extend_from_slice(b"VP8L");
    file.extend_from_slice(&u32::try_from(payload.len()).expect("small").to_le_bytes());
    file.extend_from_slice(&payload);
    file
}

#[tokio::test]
async fn game_icon_loads_from_the_media_host() {
    let media = MockServer::start().await;
    serve(&media, ICON_PATH, fixture("q.webp"), 1).await;
    let dir = tempfile::tempdir().expect("temp dir");
    let cache = cache_for(&dir, &media);
    let icon = url(&media, ICON_PATH);
    let image = still(
        cache
            .get_restricted(&icon, RestrictedKind::GameIcon)
            .await
            .expect("the icon"),
    );
    assert_eq!(image.dimensions(), (32, 32));
    // Again: from memory, no second request.
    still(
        cache
            .load_restricted(icon, RestrictedKind::GameIcon)
            .await
            .expect("the icon again"),
    );
    assert_eq!(hits(&media).await, 1);
}

#[tokio::test]
async fn off_host_game_icon_refused_before_any_request() {
    let media = MockServer::start().await;
    let elsewhere = MockServer::start().await;
    serve(&elsewhere, ICON_PATH, fixture("q.webp"), 0).await;
    let dir = tempfile::tempdir().expect("temp dir");
    let cache = cache_for(&dir, &media);

    // Another host (the other server under the name `localhost`), and `127.0.0.1` itself on
    // another port.
    let mut other_host = url(&elsewhere, ICON_PATH);
    other_host.set_host(Some("localhost")).expect("a host");
    for foreign in [other_host, url(&elsewhere, ICON_PATH)] {
        let result = cache
            .get_restricted(&foreign, RestrictedKind::GameIcon)
            .await;
        assert!(
            matches!(result, Err(ImageCacheError::NotAllowed)),
            "{foreign}: {result:?}"
        );
    }
    assert_eq!(hits(&elsewhere).await, 0, "the other server got no request");
    assert_eq!(hits(&media).await, 0);
    assert!(
        !dir.path().join("images").exists(),
        "nothing reached the disk"
    );
}

#[tokio::test]
async fn redirect_off_the_media_host_is_refused() {
    let media = MockServer::start().await;
    let elsewhere = MockServer::start().await;
    serve(&elsewhere, ICON_PATH, fixture("q.webp"), 0).await;
    let mut target = url(&elsewhere, ICON_PATH);
    target.set_host(Some("localhost")).expect("a host");
    Mock::given(method("GET"))
        .and(path(ICON_PATH))
        .respond_with(ResponseTemplate::new(302).insert_header("location", target.as_str()))
        .expect(1)
        .mount(&media)
        .await;
    let dir = tempfile::tempdir().expect("temp dir");
    let cache = cache_for(&dir, &media);
    let result = cache
        .get_restricted(&url(&media, ICON_PATH), RestrictedKind::GameIcon)
        .await;
    // Refused for good (#1510): the same URL can only be redirected the same way.
    assert!(
        matches!(result, Err(ImageCacheError::RedirectRefused)),
        "{result:?}"
    );
    assert!(result.as_ref().expect_err("refused").is_final());
    assert_eq!(
        hits(&elsewhere).await,
        0,
        "the redirect's target got no request"
    );
    // The error is logged (`ImageCache::load_restricted` warns with it) and becomes the UI's
    // `ImageError`: it names neither URL, whose path holds the icon's hash (spec §5.4).
    let error = result.expect_err("refused");
    for text in [error.to_string(), format!("{error:?}")] {
        assert!(!text.contains(ICON_PATH), "{text}");
        assert!(!text.contains("game-icons"), "{text}");
    }
}

/// What the streaming server saw: the bytes it wrote and whether it wrote all of them.
#[derive(Debug)]
struct Streamed {
    written: u64,
    completed: bool,
}

/// A server on `127.0.0.1` that answers one request with a chunked WebP-labelled body of
/// `total` bytes (no `Content-Length`), and reports how far it got.
async fn streaming_server(total: u64) -> (Url, tokio::task::JoinHandle<Streamed>) {
    let listener = TcpListener::bind("127.0.0.1:0").await.expect("bind");
    let address = listener.local_addr().expect("address");
    let task = tokio::spawn(async move {
        let (mut socket, _) = listener.accept().await.expect("a connection");
        let mut request = Vec::new();
        let mut buffer = [0u8; 1024];
        while !request.windows(4).any(|window| window == b"\r\n\r\n") {
            match socket.read(&mut buffer).await {
                Ok(0) | Err(_) => break,
                Ok(read) => request.extend_from_slice(&buffer[..read]),
            }
        }
        let head =
            "HTTP/1.1 200 OK\r\ncontent-type: image/webp\r\ntransfer-encoding: chunked\r\n\r\n";
        if socket.write_all(head.as_bytes()).await.is_err() {
            return Streamed {
                written: 0,
                completed: false,
            };
        }
        let chunk = vec![0x41u8; 16 * 1024];
        let mut written = 0u64;
        while written < total {
            let mut frame = format!("{:x}\r\n", chunk.len()).into_bytes();
            frame.extend_from_slice(&chunk);
            frame.extend_from_slice(b"\r\n");
            if socket.write_all(&frame).await.is_err() {
                return Streamed {
                    written,
                    completed: false,
                };
            }
            written += chunk.len() as u64;
        }
        let completed = socket.write_all(b"0\r\n\r\n").await.is_ok();
        Streamed { written, completed }
    });
    let url = Url::parse(&format!(
        "http://{address}/media/game-icons/steam/3f9c0a7d12e4b8a6.webp?size=32"
    ))
    .expect("url");
    (url, task)
}

#[tokio::test]
async fn game_icon_over_128_kib_cut_off_while_streaming() {
    // Far more than the socket buffers hold, so the server sees the client go away.
    const TOTAL: u64 = 256 * 1024 * 1024;
    let (icon, server) = streaming_server(TOTAL).await;
    let dir = tempfile::tempdir().expect("temp dir");
    let http = MediaHttp::new();
    http.set_media_hosts([&icon]);
    let cache = ImageCache::with_http(dir.path(), DEFAULT_MAX_MEM_BYTES, &http);
    let result = cache.get_restricted(&icon, RestrictedKind::GameIcon).await;
    assert!(
        matches!(result, Err(ImageCacheError::OverLimit(GAME_ICON_MAX_BYTES))),
        "{result:?}"
    );
    let streamed = tokio::time::timeout(Duration::from_secs(30), server)
        .await
        .expect("the server noticed in time")
        .expect("the server task");
    assert!(!streamed.completed, "{streamed:?}");
    assert!(streamed.written < TOTAL, "{streamed:?}");
    assert!(!dir.path().join("images").exists(), "nothing was kept");

    // The checked-in `big.webp`, a 32×32 icon padded past the cap: refused too.
    let media = MockServer::start().await;
    let big = fixture("big.webp");
    assert!(big.len() as u64 > GAME_ICON_MAX_BYTES);
    serve(&media, ICON_PATH, big, 1).await;
    let dir = tempfile::tempdir().expect("temp dir");
    let cache = cache_for(&dir, &media);
    let result = cache
        .get_restricted(&url(&media, ICON_PATH), RestrictedKind::GameIcon)
        .await;
    assert!(
        matches!(result, Err(ImageCacheError::OverLimit(GAME_ICON_MAX_BYTES))),
        "{result:?}"
    );
}

#[test]
fn oversized_header_refused_before_decode() {
    // 16384 × 16384 declared by a 31-byte file: refused from the header, before the decode
    // pool or a decoder is asked for anything (a decode would fail differently).
    let bytes = vp8l_header_only(16_384, 16_384);
    let result = decode_server_bytes(&bytes, Some(RestrictedKind::GameIcon));
    assert!(
        matches!(
            result,
            Err(ImageCacheError::GameIconShape {
                width: 16_384,
                height: 16_384
            })
        ),
        "{:?}",
        result.map(|_| ())
    );
    // One pixel over the edge, square: refused the same way.
    let edge = GAME_ICON_MAX_EDGE + 1;
    let result = decode_server_bytes(
        &vp8l_header_only(edge, edge),
        Some(RestrictedKind::GameIcon),
    );
    assert!(
        matches!(result, Err(ImageCacheError::GameIconShape { .. })),
        "{:?}",
        result.map(|_| ())
    );
    assert!(result.is_err_and(|error| error.is_final()));
}

#[test]
fn non_square_refused() {
    let result = decode_server_bytes(&fixture("wide.webp"), Some(RestrictedKind::GameIcon));
    assert!(
        matches!(
            result,
            Err(ImageCacheError::GameIconShape {
                width: 48,
                height: 32
            })
        ),
        "{:?}",
        result.map(|_| ())
    );
}

#[test]
fn png_and_jpeg_refused() {
    let picture = game_icon_picture('N', [1, 2, 3]);
    let mut jpeg = Cursor::new(Vec::new());
    image::DynamicImage::ImageRgba8(picture)
        .to_rgb8()
        .write_to(&mut jpeg, ImageFormat::Jpeg)
        .expect("jpeg");
    for bytes in [
        fixture("not-webp.webp"),
        jpeg.into_inner(),
        b"<svg/>".to_vec(),
    ] {
        let result = decode_server_bytes(&bytes, Some(RestrictedKind::GameIcon));
        assert!(
            matches!(result, Err(ImageCacheError::NotAGameIcon)),
            "{:?}",
            result.map(|_| ())
        );
        assert!(result.is_err_and(|error| error.is_final()));
    }
}

#[test]
fn animated_webp_gives_its_first_frame() {
    let first = game_icon_picture('A', [200, 0, 0]);
    let second = game_icon_picture('B', [0, 200, 0]);
    let file = animated_webp(&[first.clone(), second], 100).expect("an animation");
    match decode_server_bytes(&file, Some(RestrictedKind::GameIcon)).expect("decodes") {
        LoadedImage::Still(image) => assert_eq!(image, first),
        other => panic!("a still, not {other:?}"),
    }
    // The fixtures that pass decode as 32 × 32 stills.
    for name in ["q.webp", "r.webp", "race.webp"] {
        let image = decode_server_bytes(&fixture(name), Some(RestrictedKind::GameIcon))
            .expect("a fixture icon");
        assert_eq!(
            image.first().map(RgbaImage::dimensions),
            Some((32, 32)),
            "{name}"
        );
    }
}

#[tokio::test]
async fn refusal_is_final_404_is_retried() {
    let media = MockServer::start().await;
    let wide = "/media/game-icons/steam/a0c6e2f4b1d39857.webp";
    serve(&media, wide, fixture("wide.webp"), 1).await;
    let dir = tempfile::tempdir().expect("temp dir");
    let cache = cache_for(&dir, &media);
    // A refusal reaches the UI as `refused`, which it never asks again.
    let error = cache
        .load_restricted(url(&media, wide), RestrictedKind::GameIcon)
        .await
        .expect_err("not square");
    assert!(error.is_refused(), "{error:?}");
    assert!(
        !dir.path().join("images").exists(),
        "a refused icon is not kept"
    );

    // A 404 (the race: the server has not stored the icon yet) is not final; the next try
    // loads it.
    let race = "/media/game-icons/steam/7d4a0c9e1b2f6385.webp";
    Mock::given(method("GET"))
        .and(path(race))
        .respond_with(ResponseTemplate::new(404))
        .up_to_n_times(1)
        .expect(1)
        .mount(&media)
        .await;
    serve(&media, race, fixture("race.webp"), 1).await;
    let error = cache
        .load_restricted(url(&media, race), RestrictedKind::GameIcon)
        .await
        .expect_err("404 first");
    assert!(!error.is_refused(), "{error:?}");
    let image = still(
        cache
            .load_restricted(url(&media, race), RestrictedKind::GameIcon)
            .await
            .expect("then the icon"),
    );
    assert_eq!(image.dimensions(), (32, 32));
}

#[tokio::test]
async fn game_icon_disk_key_is_prefixed() {
    let media = MockServer::start().await;
    // Once as a game icon, once as an ordinary image: two cache files.
    serve(&media, ICON_PATH, fixture("q.webp"), 2).await;
    let dir = tempfile::tempdir().expect("temp dir");
    let cache = cache_for(&dir, &media);
    let icon = url(&media, ICON_PATH);
    cache
        .get_restricted(&icon, RestrictedKind::GameIcon)
        .await
        .expect("the icon");
    let hex = |text: String| -> String {
        Sha256::digest(text.as_bytes())
            .iter()
            .map(|byte| format!("{byte:02x}"))
            .collect()
    };
    let restricted = dir
        .path()
        .join("images")
        .join(hex(format!("v{IMAGE_CACHE_VERSION}:r:game-icon:{icon}")));
    assert!(restricted.is_file(), "{restricted:?}");
    cache.get(&icon).await.expect("an ordinary load");
    let ordinary = dir
        .path()
        .join("images")
        .join(hex(format!("v{IMAGE_CACHE_VERSION}:{icon}")));
    assert!(ordinary.is_file(), "{ordinary:?}");
    assert_ne!(restricted, ordinary);
    // A fresh cache on the same directory loads the icon from disk, without a request.
    let again = cache_for(&dir, &media);
    still(
        again
            .get_restricted(&icon, RestrictedKind::GameIcon)
            .await
            .expect("from disk"),
    );
    assert_eq!(hits(&media).await, 2);
}

/// #1523: a game's cover picture, a 128 px square WebP beside the icons, loads restricted
/// from the media host like an icon; 129 px is refused from its header, before any pixel.
#[tokio::test]
async fn cover_picture_of_128_loads_and_129_is_refused() {
    const COVER_PATH: &str = "/media/game-icons/steam/6a1e5c3b9d07f24e.webp";
    assert_eq!(GAME_ICON_MAX_EDGE, 128);
    let media = MockServer::start().await;
    let cover = fixture("q-cover.webp");
    assert!(cover.len() as u64 <= GAME_ICON_MAX_BYTES);
    serve(&media, COVER_PATH, cover, 1).await;
    let dir = tempfile::tempdir().expect("temp dir");
    let cache = cache_for(&dir, &media);
    let target = Url::parse(&format!("{}{COVER_PATH}?size=128", media.uri())).expect("url");
    let image = still(
        cache
            .get_restricted(&target, RestrictedKind::GameIcon)
            .await
            .expect("the cover"),
    );
    assert_eq!(image.dimensions(), (128, 128));
    let result = decode_server_bytes(&vp8l_header_only(129, 129), Some(RestrictedKind::GameIcon));
    assert!(
        matches!(
            result,
            Err(ImageCacheError::GameIconShape {
                width: 129,
                height: 129
            })
        ),
        "{:?}",
        result.map(|_| ())
    );
}

/// #1523: a cover URL on another host is refused before any request, as an icon's is.
#[tokio::test]
async fn off_host_cover_refused_before_any_request() {
    let media = MockServer::start().await;
    let elsewhere = MockServer::start().await;
    serve(
        &elsewhere,
        "/media/game-icons/steam/6a1e5c3b9d07f24e.webp",
        fixture("q-cover.webp"),
        0,
    )
    .await;
    let dir = tempfile::tempdir().expect("temp dir");
    let cache = cache_for(&dir, &media);
    let target = Url::parse(&format!(
        "{}/media/game-icons/steam/6a1e5c3b9d07f24e.webp?size=128",
        elsewhere.uri()
    ))
    .expect("url");
    let result = cache
        .get_restricted(&target, RestrictedKind::GameIcon)
        .await;
    assert!(
        matches!(result, Err(ImageCacheError::NotAllowed)),
        "{:?}",
        result.map(|_| ())
    );
    assert_eq!(hits(&elsewhere).await, 0);
}

/// Review of #1523, item 4: a cover the media host answers `404` for is final for the run
/// (`GameCover`): refused, and not kept; the same `404` for an icon stays a plain failure,
/// retried as before (the race of a first play). A `500` for a cover is retried too.
#[tokio::test]
async fn cover_404_is_final_icon_404_and_cover_500_are_not() {
    const COVER: &str = "/media/game-icons/steam/6a1e5c3b9d07f24e.webp";
    const BROKEN: &str = "/media/game-icons/steam/d2b0f8e6a4c13579.webp";
    let media = MockServer::start().await;
    Mock::given(method("GET"))
        .and(path(COVER))
        .respond_with(ResponseTemplate::new(404))
        .mount(&media)
        .await;
    Mock::given(method("GET"))
        .and(path(BROKEN))
        .respond_with(ResponseTemplate::new(500))
        .mount(&media)
        .await;
    let dir = tempfile::tempdir().expect("temp dir");
    let cache = cache_for(&dir, &media);
    let error = cache
        .load_restricted(url(&media, COVER), RestrictedKind::GameCover)
        .await
        .expect_err("404");
    assert!(error.is_refused(), "a missing cover is final: {error:?}");
    let error = cache
        .load_restricted(url(&media, COVER), RestrictedKind::GameIcon)
        .await
        .expect_err("404");
    assert!(!error.is_refused(), "a missing icon is not: {error:?}");
    let error = cache
        .load_restricted(url(&media, BROKEN), RestrictedKind::GameCover)
        .await
        .expect_err("500");
    assert!(!error.is_refused(), "a 500 is retried: {error:?}");
    assert!(!dir.path().join("images").exists(), "nothing kept");
}

/// `q.webp` in the extended container (`VP8X`, then its `VP8L`) followed by an unknown
/// `XPAD` chunk, so that the file is exactly `total` bytes (even): a valid 32 x 32 icon.
fn icon_of_size(total: usize) -> Vec<u8> {
    fn chunk(out: &mut Vec<u8>, name: &[u8; 4], payload: &[u8]) {
        out.extend_from_slice(name);
        out.extend_from_slice(&u32::try_from(payload.len()).expect("small").to_le_bytes());
        out.extend_from_slice(payload);
        if payload.len() % 2 == 1 {
            out.push(0);
        }
    }
    let simple = fixture("q.webp");
    assert_eq!(&simple[12..16], b"VP8L", "the fixture is lossless");
    let mut body = b"WEBP".to_vec();
    let mut vp8x = vec![0x10, 0, 0, 0];
    vp8x.extend_from_slice(&31u32.to_le_bytes()[..3]);
    vp8x.extend_from_slice(&31u32.to_le_bytes()[..3]);
    chunk(&mut body, b"VP8X", &vp8x);
    body.extend_from_slice(&simple[12..]);
    if body.len() % 2 == 1 {
        body.push(0);
    }
    let padding = total - 8 - body.len() - 8;
    chunk(&mut body, b"XPAD", &vec![0; padding]);
    let mut file = b"RIFF".to_vec();
    file.extend_from_slice(&u32::try_from(body.len()).expect("small").to_le_bytes());
    file.extend_from_slice(&body);
    assert_eq!(file.len(), total);
    file
}

/// Review of #1523, item 6: the game picture cap is 128 KiB: a picture of exactly that is
/// taken, one byte more is cut off while it streams (no length declared).
#[tokio::test]
async fn game_picture_of_128_kib_taken_one_byte_more_cut_off() {
    assert_eq!(GAME_ICON_MAX_BYTES, 128 * 1024);
    let cap = usize::try_from(GAME_ICON_MAX_BYTES).expect("fits");
    let media = MockServer::start().await;
    serve(&media, ICON_PATH, icon_of_size(cap), 1).await;
    let dir = tempfile::tempdir().expect("temp dir");
    let cache = cache_for(&dir, &media);
    let image = still(
        cache
            .get_restricted(&url(&media, ICON_PATH), RestrictedKind::GameCover)
            .await
            .expect("a picture at the cap"),
    );
    assert_eq!(image.dimensions(), (32, 32));

    let (over, server) = streaming_server(GAME_ICON_MAX_BYTES + 1).await;
    let dir = tempfile::tempdir().expect("temp dir");
    let http = MediaHttp::new();
    http.set_media_hosts([&over]);
    let cache = ImageCache::with_http(dir.path(), DEFAULT_MAX_MEM_BYTES, &http);
    // The streaming server answers one request.
    let result = cache.get_restricted(&over, RestrictedKind::GameCover).await;
    assert!(
        matches!(result, Err(ImageCacheError::OverLimit(GAME_ICON_MAX_BYTES))),
        "{:?}",
        result.map(|_| ())
    );
    let _ = tokio::time::timeout(Duration::from_secs(30), server).await;
}
