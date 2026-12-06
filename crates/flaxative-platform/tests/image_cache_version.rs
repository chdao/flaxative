//! The image cache's version (#1526, fix 1): `IMAGE_CACHE_VERSION` is mixed into every disk and
//! memory key, so a release that bumps it never reads what an older build kept (game covers
//! cached at 64 px under the `size=128` URL, name banner stills of the old quality). The old
//! files are never served, still count against the disk budget and are pruned when it needs room.
//!
//! Every server here is local (wiremock on `127.0.0.1`).

use std::io::Cursor;
use std::path::{Path, PathBuf};
use std::time::{Duration, SystemTime};

use flaxative_platform::images::{DEFAULT_MAX_MEM_BYTES, IMAGE_CACHE_VERSION, ImageCache};
use flaxative_platform::media_source::MediaHttp;
use flaxative_ui::images::{LoadedImage, RestrictedBytes, RestrictedKind};
use image::{ImageFormat, Rgba, RgbaImage};
use sha2::{Digest, Sha256};
use url::Url;
use wiremock::matchers::{method, path};
use wiremock::{Mock, MockServer, ResponseTemplate};

fn hex(text: &str) -> String {
    Sha256::digest(text.as_bytes())
        .iter()
        .map(|byte| format!("{byte:02x}"))
        .collect()
}

fn picture(edge: u32, blue: u8) -> RgbaImage {
    RgbaImage::from_fn(edge, edge, |x, y| {
        #[allow(clippy::cast_possible_truncation)]
        Rgba([x as u8, y as u8, blue, 255])
    })
}

fn encode(image: &RgbaImage, format: ImageFormat) -> Vec<u8> {
    let mut bytes = Cursor::new(Vec::new());
    image.write_to(&mut bytes, format).expect("encode");
    bytes.into_inner()
}

async fn serve(server: &MockServer, route: &str, body: Vec<u8>, mime: &str) {
    Mock::given(method("GET"))
        .and(path(route))
        .respond_with(ResponseTemplate::new(200).set_body_raw(body, mime))
        .mount(server)
        .await;
}

async fn hits(server: &MockServer) -> usize {
    server.received_requests().await.unwrap_or_default().len()
}

fn cache_for(dir: &Path, media: &MockServer) -> ImageCache {
    let http = MediaHttp::new();
    let cache = ImageCache::with_http(dir, DEFAULT_MAX_MEM_BYTES, &http);
    http.set_media_hosts([&Url::parse(&format!("{}/media/", media.uri())).expect("url")]);
    cache
}

/// Writes `bytes` under `name` in the disk tier, last used an hour ago.
fn plant(dir: &Path, name: &str, bytes: &[u8]) -> PathBuf {
    let images = dir.join("images");
    std::fs::create_dir_all(&images).expect("the disk tier");
    let file = images.join(name);
    std::fs::write(&file, bytes).expect("plant");
    let old = SystemTime::now() - Duration::from_secs(3600);
    std::fs::File::options()
        .write(true)
        .open(&file)
        .and_then(|handle| handle.set_modified(old))
        .expect("age the file");
    file
}

// The keys before #1526 had no version; the first versioned build is 2.
const _: () = assert!(IMAGE_CACHE_VERSION >= 2);

/// A plain load whose URL has a file under the key an older build used is answered by the
/// server, not by that file, and the new key's file is another one.
#[tokio::test]
async fn a_file_under_the_old_plain_key_is_not_served() {
    let media = MockServer::start().await;
    let route = "/media/avatars/1/abc.png";
    let fresh = picture(8, 200);
    serve(&media, route, encode(&fresh, ImageFormat::Png), "image/png").await;
    let dir = tempfile::tempdir().expect("tempdir");
    let url = Url::parse(&format!("{}{route}?size=64", media.uri())).expect("url");
    let stale = plant(
        dir.path(),
        &hex(url.as_str()),
        &encode(&picture(8, 10), ImageFormat::Png),
    );

    let cache = cache_for(dir.path(), &media);
    assert_eq!(
        cache.get(&url).await.expect("load"),
        LoadedImage::Still(fresh)
    );
    assert_eq!(hits(&media).await, 1, "asked the server");
    assert!(stale.is_file(), "the old file is left to the pruning");
    let files = std::fs::read_dir(dir.path().join("images"))
        .expect("dir")
        .count();
    assert_eq!(files, 2, "the new key has a file of its own");
}

/// The same for every restricted kind that keeps a picture: a game cover cached at 64 px under
/// the `size=128` URL before the server's fix is not served any more.
#[tokio::test]
async fn files_under_the_old_restricted_keys_are_not_served() {
    let media = MockServer::start().await;
    let cases = [
        (
            RestrictedKind::GameCover,
            "r:game-cover:",
            "/media/game-icons/steam/0123456789abcdef.webp",
            "?size=128",
            128,
            128,
        ),
        (
            RestrictedKind::GameIcon,
            "r:game-icon:",
            "/media/game-icons/steam/fedcba9876543210.webp",
            "?size=64",
            64,
            64,
        ),
        (
            RestrictedKind::NameplateStill,
            "r:plate-still:",
            "/media/nameplates/1445000000000000001/5d41402a.webp",
            "?size=640",
            640,
            128,
        ),
        (
            RestrictedKind::NameplateAnimated,
            "r:plate-animated:",
            "/media/nameplates/1445000000000000001/a_5d41402a.webp",
            "?size=640&animated=true",
            640,
            128,
        ),
    ];
    let dir = tempfile::tempdir().expect("tempdir");
    for (_, prefix, route, query, width, height) in cases {
        let fresh = RgbaImage::from_pixel(width, height, Rgba([0, 0, 200, 255]));
        serve(
            &media,
            route,
            encode(&fresh, ImageFormat::WebP),
            "image/webp",
        )
        .await;
        let url = Url::parse(&format!("{}{route}{query}", media.uri())).expect("url");
        // What an older build kept: a smaller picture of another colour.
        let small = RgbaImage::from_pixel(width / 2, height / 2, Rgba([200, 0, 0, 255]));
        plant(
            dir.path(),
            &hex(&format!("{prefix}{url}")),
            &encode(&small, ImageFormat::WebP),
        );
    }
    let cache = cache_for(dir.path(), &media);
    for (n, (kind, _, route, query, width, height)) in cases.into_iter().enumerate() {
        let url = Url::parse(&format!("{}{route}{query}", media.uri())).expect("url");
        let found = cache.get_restricted(&url, kind).await.expect("load");
        let RestrictedBytes::Image(image) = found else {
            panic!("an image");
        };
        let first = image.first().expect("pixels");
        assert_eq!(first.dimensions(), (width, height), "{kind:?}");
        assert_eq!(first.get_pixel(0, 0).0, [0, 0, 200, 255], "{kind:?}");
        assert_eq!(hits(&media).await, n + 1, "{kind:?} asked the server");
    }
}

/// Old files count against the budget and, being the files used longest ago, are the first
/// pruned when a write needs room; the new entries stay.
#[tokio::test]
async fn old_files_are_counted_and_pruned_first() {
    let media = MockServer::start().await;
    let mut bodies = Vec::new();
    for index in 0..3u8 {
        let body = encode(&picture(32, index * 60), ImageFormat::Png);
        serve(
            &media,
            &format!("/new{index}.png"),
            body.clone(),
            "image/png",
        )
        .await;
        bodies.push(body);
    }
    let dir = tempfile::tempdir().expect("tempdir");
    // Two old files, each as large as a new one, under keys no build reads any more.
    let old_size = bodies[0].len();
    let stale: Vec<PathBuf> = (0..2)
        .map(|n| {
            plant(
                dir.path(),
                &hex(&format!("old entry {n}")),
                &vec![7; old_size],
            )
        })
        .collect();
    let max = bodies.iter().map(|body| body.len() as u64).sum::<u64>() + old_size as u64 / 2;
    let cache = cache_for(dir.path(), &media).with_max_disk_bytes(max);
    for index in 0..3 {
        let url = Url::parse(&format!("{}/new{index}.png", media.uri())).expect("url");
        cache.get(&url).await.expect("load");
    }
    for file in &stale {
        assert!(!file.exists(), "an old file was pruned: {file:?}");
    }
    let on_disk: u64 = std::fs::read_dir(dir.path().join("images"))
        .expect("dir")
        .flatten()
        .map(|entry| entry.metadata().expect("metadata").len())
        .sum();
    assert!(on_disk <= max, "{on_disk} > {max}");
    // The newest entry is still served from disk.
    let again = cache_for(dir.path(), &media);
    let url = Url::parse(&format!("{}/new2.png", media.uri())).expect("url");
    again.get(&url).await.expect("from disk");
    assert_eq!(hits(&media).await, 3);
}
