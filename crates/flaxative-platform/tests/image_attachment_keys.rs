//! Attachment cache keys (#1526, fix 3): a message attachment's URL on a media host
//! (`.../attachments/...`) is signed (`ex`, `is`, `hm`, `uc`), and the signature rolls every
//! 12 hours. The cache keys it without those parameters (the others in a canonical order), so
//! the same attachment under a newer signature is a hit, in memory and on disk, while the
//! request still carries the full signed URL. Another size or format, another host, or a host
//! that is not a media host keeps its own entry. An expired URL's error never touches the
//! cached copy.
//!
//! Every server here is local (wiremock on `127.0.0.1`).

use std::io::Cursor;
use std::path::Path;

use flaxative_platform::images::{DEFAULT_MAX_MEM_BYTES, ImageCache, ImageCacheError};
use flaxative_platform::media_source::MediaHttp;
use flaxative_ui::images::LoadedImage;
use image::{ImageFormat, Rgba, RgbaImage};
use url::Url;
use wiremock::matchers::{method, path};
use wiremock::{Mock, MockServer, ResponseTemplate};

const ROUTE: &str = "/media/attachments/1445/1560/cat.png";

fn picture(blue: u8) -> RgbaImage {
    RgbaImage::from_fn(12, 12, |x, y| {
        #[allow(clippy::cast_possible_truncation)]
        Rgba([x as u8, y as u8, blue, 255])
    })
}

fn png(image: &RgbaImage) -> Vec<u8> {
    let mut bytes = Cursor::new(Vec::new());
    image
        .write_to(&mut bytes, ImageFormat::Png)
        .expect("encode");
    bytes.into_inner()
}

async fn serve(server: &MockServer, image: &RgbaImage) {
    Mock::given(method("GET"))
        .and(path(ROUTE))
        .respond_with(ResponseTemplate::new(200).set_body_raw(png(image), "image/png"))
        .mount(server)
        .await;
}

/// The queries the server saw, in order.
async fn queries(server: &MockServer) -> Vec<String> {
    server
        .received_requests()
        .await
        .unwrap_or_default()
        .iter()
        .map(|request| request.url.query().unwrap_or("").to_owned())
        .collect()
}

/// A cache whose media hosts are `media`.
fn cache_for(dir: &Path, media: &[&MockServer]) -> ImageCache {
    let http = MediaHttp::new();
    let cache = ImageCache::with_http(dir, DEFAULT_MAX_MEM_BYTES, &http);
    let endpoints: Vec<Url> = media
        .iter()
        .map(|server| Url::parse(&format!("{}/media/", server.uri())).expect("url"))
        .collect();
    http.set_media_hosts(&endpoints);
    cache
}

fn signed(server: &MockServer, query: &str) -> Url {
    Url::parse(&format!("{}{ROUTE}?{query}", server.uri())).expect("url")
}

const FIRST: &str = "ex=6a1b2c3d&is=6a1a3fbd&hm=0123abcd&width=320&format=webp";
const LATER: &str = "format=webp&ex=6a1c7dbd&hm=fedc9876&is=6a1b913d&uc=1&width=320";

#[tokio::test]
async fn the_same_attachment_under_a_newer_signature_is_one_download() {
    let media = MockServer::start().await;
    let image = picture(30);
    serve(&media, &image).await;
    let dir = tempfile::tempdir().expect("tempdir");
    let cache = cache_for(dir.path(), &[&media]);
    let first = signed(&media, FIRST);
    let later = signed(&media, LATER);

    assert_eq!(
        cache.get(&first).await.expect("first"),
        LoadedImage::Still(image.clone())
    );
    assert!(cache.is_in_memory(&later), "one entry in memory");
    assert_eq!(
        cache.get(&later).await.expect("from memory"),
        LoadedImage::Still(image.clone())
    );
    // A new run: from disk.
    let next_run = cache_for(dir.path(), &[&media]);
    assert_eq!(
        next_run.get(&later).await.expect("from disk"),
        LoadedImage::Still(image)
    );
    assert_eq!(
        std::fs::read_dir(dir.path().join("images"))
            .expect("dir")
            .count(),
        1
    );
    // The request carried the full signed URL.
    assert_eq!(queries(&media).await, vec![FIRST.to_owned()]);
}

#[tokio::test]
async fn another_size_or_format_is_another_entry() {
    let media = MockServer::start().await;
    serve(&media, &picture(30)).await;
    let dir = tempfile::tempdir().expect("tempdir");
    let cache = cache_for(dir.path(), &[&media]);
    cache.get(&signed(&media, FIRST)).await.expect("320");
    cache
        .get(&signed(&media, &FIRST.replace("width=320", "width=640")))
        .await
        .expect("640");
    cache
        .get(&signed(&media, &FIRST.replace("format=webp", "format=png")))
        .await
        .expect("png");
    assert_eq!(queries(&media).await.len(), 3);
}

#[tokio::test]
async fn another_host_is_another_entry() {
    let media = MockServer::start().await;
    let other = MockServer::start().await;
    let stranger = MockServer::start().await;
    for server in [&media, &other, &stranger] {
        serve(server, &picture(30)).await;
    }
    let dir = tempfile::tempdir().expect("tempdir");
    let cache = cache_for(dir.path(), &[&media, &other]);
    for server in [&media, &other] {
        cache.get(&signed(server, FIRST)).await.expect("load");
        cache.get(&signed(server, LATER)).await.expect("load again");
    }
    // `stranger` is not a media host: nothing is asked of it (#1497).
    for query in [FIRST, LATER] {
        assert!(matches!(
            cache.get(&signed(&stranger, query)).await,
            Err(ImageCacheError::NotAllowed)
        ));
    }
    assert_eq!(queries(&media).await.len(), 1);
    assert_eq!(queries(&other).await.len(), 1, "a host of its own");
    assert_eq!(queries(&stranger).await.len(), 0, "off the media hosts");
}

/// A URL whose signature expired answers 403 or 404: the copy cached under the attachment's
/// key is still served, and an error for a variant leaves it alone.
#[tokio::test]
async fn an_expired_signature_neither_poisons_nor_evicts_the_copy() {
    let media = MockServer::start().await;
    let image = picture(30);
    serve(&media, &image).await;
    let dir = tempfile::tempdir().expect("tempdir");
    cache_for(dir.path(), &[&media])
        .get(&signed(&media, FIRST))
        .await
        .expect("first");
    media.reset().await;
    Mock::given(method("GET"))
        .respond_with(ResponseTemplate::new(404))
        .up_to_n_times(1)
        .mount(&media)
        .await;
    Mock::given(method("GET"))
        .respond_with(ResponseTemplate::new(403))
        .mount(&media)
        .await;

    let cache = cache_for(dir.path(), &[&media]);
    let variant = signed(&media, &FIRST.replace("width=320", "width=640"));
    assert!(matches!(
        cache.get(&variant).await,
        Err(ImageCacheError::Status(404))
    ));
    assert!(matches!(
        cache.get(&variant).await,
        Err(ImageCacheError::Status(403))
    ));
    assert_eq!(
        cache
            .get(&signed(&media, LATER))
            .await
            .expect("still cached"),
        LoadedImage::Still(image.clone())
    );
    let next_run = cache_for(dir.path(), &[&media]);
    assert_eq!(
        next_run
            .get(&signed(&media, FIRST))
            .await
            .expect("still on disk"),
        LoadedImage::Still(image)
    );
    assert_eq!(
        queries(&media).await.len(),
        2,
        "only the variant was asked for"
    );
}

/// `forget` of one signature drops the attachment under every signature.
#[tokio::test]
async fn forget_reaches_the_attachment_under_any_signature() {
    let media = MockServer::start().await;
    serve(&media, &picture(30)).await;
    let dir = tempfile::tempdir().expect("tempdir");
    let cache = cache_for(dir.path(), &[&media]);
    cache.get(&signed(&media, FIRST)).await.expect("load");
    cache.forget(&signed(&media, LATER));
    assert!(!cache.is_in_memory(&signed(&media, FIRST)));
    assert_eq!(
        std::fs::read_dir(dir.path().join("images"))
            .expect("dir")
            .count(),
        0
    );
}
