//! `ImageCache::forget` (personal name banners client plan, Task 6; spec §8.4; Decision 5): a
//! member's own banner that was replaced or removed leaves this client, memory and disk, the
//! plain key and the restricted ones alike; nothing else is touched; a load still on its way
//! does not bring it back; and the UI's image map is told (`ImageLoader::forgotten_since`).
//!
//! Every server here is local (wiremock on `127.0.0.1`); nothing names the live instance.

use std::io::Cursor;
use std::path::Path;
use std::time::Duration;

use flaxative_platform::images::{DEFAULT_MAX_MEM_BYTES, ImageCache};
use flaxative_platform::media_source::MediaHttp;
use flaxative_ui::images::{ImageLoader, RestrictedKind};
use image::{ImageFormat, Rgba, RgbaImage};
use url::Url;
use wiremock::matchers::{method, path};
use wiremock::{Mock, MockServer, ResponseTemplate};

/// A 640 x 128 banner, as the server stores them, in its own colour.
fn banner_webp(blue: u8) -> Vec<u8> {
    let image = RgbaImage::from_fn(640, 128, |x, y| {
        #[allow(clippy::cast_possible_truncation)]
        Rgba([x as u8, y as u8, blue, 255])
    });
    let mut bytes = Cursor::new(Vec::new());
    image.write_to(&mut bytes, ImageFormat::WebP).expect("webp");
    bytes.into_inner()
}

async fn serve(server: &MockServer, route: &str, body: Vec<u8>, delay: Duration) {
    Mock::given(method("GET"))
        .and(path(route))
        .respond_with(
            ResponseTemplate::new(200)
                .set_body_raw(body, "image/webp")
                .set_delay(delay),
        )
        .mount(server)
        .await;
}

fn url(server: &MockServer, route: &str) -> Url {
    Url::parse(&format!("{}{route}?size=640", server.uri())).expect("url")
}

fn cache_for(dir: &tempfile::TempDir, media: &MockServer) -> ImageCache {
    let http = MediaHttp::new();
    let cache = ImageCache::with_http(dir.path(), DEFAULT_MAX_MEM_BYTES, &http);
    http.set_media_hosts([&Url::parse(&format!("{}/media/", media.uri())).expect("url")]);
    cache
}

/// The files of the disk tier.
fn files(dir: &Path) -> usize {
    std::fs::read_dir(dir.join("images")).map_or(0, |entries| {
        entries
            .filter_map(Result::ok)
            .filter(|entry| entry.path().is_file())
            .count()
    })
}

async fn requests(server: &MockServer, route: &str) -> usize {
    server
        .received_requests()
        .await
        .unwrap_or_default()
        .iter()
        .filter(|request| request.url.path() == route)
        .count()
}

const OLD: &str = "/media/nameplates/1445000000000000001/5d41402a.webp";
const NEIGHBOUR: &str = "/media/nameplates/1560000000000000101/1f2e3d4c.webp";

/// Review Focus 3: a banner loaded restricted and ordinarily is on disk twice; `forget`
/// removes both files and the memory entries, and the next load asks the server again.
#[tokio::test]
async fn forget_removes_memory_and_disk_files() {
    let media = MockServer::start().await;
    serve(&media, OLD, banner_webp(10), Duration::ZERO).await;
    let dir = tempfile::tempdir().expect("tempdir");
    let cache = cache_for(&dir, &media);
    let banner = url(&media, OLD);

    cache
        .get_restricted(&banner, RestrictedKind::NameplateStill)
        .await
        .expect("restricted load");
    cache.get(&banner).await.expect("ordinary load");
    assert_eq!(files(dir.path()), 2, "two keys, two files");
    assert!(cache.is_in_memory(&banner));
    assert!(cache.is_restricted_in_memory(&banner, RestrictedKind::NameplateStill));
    assert_eq!(requests(&media, OLD).await, 2);

    cache.forget(&banner);
    assert_eq!(files(dir.path()), 0);
    assert!(!cache.is_in_memory(&banner));
    assert!(!cache.is_restricted_in_memory(&banner, RestrictedKind::NameplateStill));

    cache
        .get_restricted(&banner, RestrictedKind::NameplateStill)
        .await
        .expect("loaded again");
    assert_eq!(requests(&media, OLD).await, 3, "from the server again");
}

#[tokio::test]
async fn forget_of_an_unknown_url_is_a_no_op() {
    let media = MockServer::start().await;
    serve(&media, NEIGHBOUR, banner_webp(20), Duration::ZERO).await;
    let dir = tempfile::tempdir().expect("tempdir");
    let cache = cache_for(&dir, &media);
    // Before anything was ever written (no directory yet), and after.
    cache.forget(&url(&media, OLD));
    let neighbour = url(&media, NEIGHBOUR);
    cache
        .get_restricted(&neighbour, RestrictedKind::NameplateStill)
        .await
        .expect("load");
    cache.forget(&url(&media, OLD));
    assert_eq!(files(dir.path()), 1);
    assert!(cache.is_restricted_in_memory(&neighbour, RestrictedKind::NameplateStill));
}

/// Review Focus 3: a community banner beside it stays, memory and disk.
#[tokio::test]
async fn forget_never_touches_other_urls() {
    let media = MockServer::start().await;
    serve(&media, OLD, banner_webp(10), Duration::ZERO).await;
    serve(&media, NEIGHBOUR, banner_webp(20), Duration::ZERO).await;
    let dir = tempfile::tempdir().expect("tempdir");
    let cache = cache_for(&dir, &media);
    let banner = url(&media, OLD);
    let neighbour = url(&media, NEIGHBOUR);
    for target in [&banner, &neighbour] {
        cache
            .get_restricted(target, RestrictedKind::NameplateStill)
            .await
            .expect("load");
    }
    // The same path at another size is another URL: not forgotten either.
    let other_size = Url::parse(&banner.as_str().replace("size=640", "size=320")).expect("url");
    cache
        .get_restricted(&other_size, RestrictedKind::NameplateStill)
        .await
        .expect("load");
    assert_eq!(files(dir.path()), 3);
    cache.forget(&banner);
    assert_eq!(files(dir.path()), 2);
    assert!(cache.is_restricted_in_memory(&neighbour, RestrictedKind::NameplateStill));
    assert!(cache.is_restricted_in_memory(&other_size, RestrictedKind::NameplateStill));
    assert_eq!(requests(&media, NEIGHBOUR).await, 1);
}

/// A forget while the load of that URL is on its way leaves nothing behind once the load ends.
#[tokio::test]
async fn forget_during_a_load_does_not_resurrect() {
    let media = MockServer::start().await;
    serve(&media, OLD, banner_webp(10), Duration::from_millis(400)).await;
    let dir = tempfile::tempdir().expect("tempdir");
    let cache = cache_for(&dir, &media);
    let banner = url(&media, OLD);
    let loading = {
        let cache = cache.clone();
        let banner = banner.clone();
        tokio::spawn(async move {
            cache
                .get_restricted(&banner, RestrictedKind::NameplateAnimated)
                .await
        })
    };
    // The request reached the server; its answer is still delayed.
    for _ in 0..100 {
        if requests(&media, OLD).await > 0 {
            break;
        }
        tokio::time::sleep(Duration::from_millis(5)).await;
    }
    assert_eq!(requests(&media, OLD).await, 1);
    cache.forget(&banner);
    let _ = loading.await.expect("the load task");
    assert_eq!(files(dir.path()), 0, "not written back");
    assert!(!cache.is_restricted_in_memory(&banner, RestrictedKind::NameplateAnimated));
}

/// What the UI's image map reads: each URL forgotten since what it last saw, once.
#[tokio::test]
async fn forgotten_since_lists_each_url_once() {
    let media = MockServer::start().await;
    let dir = tempfile::tempdir().expect("tempdir");
    let cache = cache_for(&dir, &media);
    let loader: &dyn ImageLoader = &cache;
    let none = loader.forgotten_since(0);
    assert!(none.urls.is_empty() && !none.missed);
    let first = url(&media, OLD);
    let second = url(&media, NEIGHBOUR);
    loader.forget(&first);
    loader.forget(&second);
    let later = loader.forgotten_since(none.mark);
    assert_eq!(later.urls, vec![first, second]);
    assert!(!later.missed);
    let again = loader.forgotten_since(later.mark);
    assert!(again.urls.is_empty() && !again.missed);
}

/// #1522 item 5: more forgets between two reads than the cache keeps for the UI (256): the
/// reader is told it missed some, so it can drop every picture; a reader that kept up is not.
#[tokio::test]
async fn forgotten_since_says_when_some_were_missed() {
    let media = MockServer::start().await;
    let dir = tempfile::tempdir().expect("tempdir");
    let cache = cache_for(&dir, &media);
    let loader: &dyn ImageLoader = &cache;
    let start = loader.forgotten_since(0);
    let forget = |n: u32| {
        let other = Url::parse(&format!(
            "{}/media/nameplates/1560000000000000101/{n:08x}.webp?size=640",
            media.uri()
        ))
        .expect("url");
        loader.forget(&other);
    };
    for n in 0..256 {
        forget(n);
    }
    let kept_up = loader.forgotten_since(start.mark);
    assert_eq!(kept_up.urls.len(), 256);
    assert!(!kept_up.missed, "every one is still kept");
    for n in 256..600 {
        forget(n);
    }
    let behind = loader.forgotten_since(kept_up.mark);
    assert!(behind.missed, "344 forgets, 256 kept");
    assert_eq!(behind.urls.len(), 256);
    let caught_up = loader.forgotten_since(behind.mark);
    assert!(caught_up.urls.is_empty() && !caught_up.missed);
    // From the start: missed too.
    assert!(loader.forgotten_since(0).missed);
}

/// Review nit: a load on its way across a forget of its URL and then so many other forgets
/// that the cache drops its per-key marks still keeps nothing: a dropped mark reads as the
/// floor the drop left, never as "never forgotten".
#[tokio::test]
async fn forget_flood_during_a_load_does_not_resurrect() {
    let media = MockServer::start().await;
    serve(&media, OLD, banner_webp(20), Duration::from_millis(600)).await;
    let dir = tempfile::tempdir().expect("tempdir");
    let cache = cache_for(&dir, &media);
    let banner = url(&media, OLD);
    let loading = {
        let cache = cache.clone();
        let banner = banner.clone();
        tokio::spawn(async move {
            cache
                .get_restricted(&banner, RestrictedKind::NameplateAnimated)
                .await
        })
    };
    for _ in 0..100 {
        if requests(&media, OLD).await > 0 {
            break;
        }
        tokio::time::sleep(Duration::from_millis(5)).await;
    }
    assert_eq!(requests(&media, OLD).await, 1);
    cache.forget(&banner);
    // Past the most keys the cache keeps marks for (4096, three keys a forget).
    for n in 0..1400_u32 {
        let other = Url::parse(&format!(
            "{}/media/nameplates/1560000000000000101/{n:08x}.webp?size=640",
            media.uri()
        ))
        .expect("url");
        cache.forget(&other);
    }
    let _ = loading.await.expect("the load task");
    assert_eq!(files(dir.path()), 0, "not written back");
    assert!(!cache.is_restricted_in_memory(&banner, RestrictedKind::NameplateAnimated));
}
