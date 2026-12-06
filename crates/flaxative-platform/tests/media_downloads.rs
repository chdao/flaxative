//! `ImageCache::download_bytes` (#1568): a GIF chosen as a community icon or banner is
//! downloaded as it is, only from the media hosts (refused before any request elsewhere), cut
//! off once over its cap, and nothing of it is kept.
//!
//! Every server here is local (wiremock on `127.0.0.1`); nothing names the live instance.

use flaxative_platform::images::{DEFAULT_MAX_MEM_BYTES, ImageCache, ImageCacheError};
use flaxative_platform::media_source::MediaHttp;
use url::Url;
use wiremock::matchers::{method, path};
use wiremock::{Mock, MockServer, ResponseTemplate};

const GIF: &[u8] = b"GIF89a\x01\x00\x01\x00\x00\x00\x00;";

async fn serve(server: &MockServer, route: &str, body: Vec<u8>, times: u64) {
    Mock::given(method("GET"))
        .and(path(route))
        .respond_with(ResponseTemplate::new(200).set_body_raw(body, "image/gif"))
        .expect(times)
        .mount(server)
        .await;
}

fn url(server: &MockServer, route: &str) -> Url {
    Url::parse(&format!("{}{route}", server.uri())).expect("url")
}

#[tokio::test]
async fn downloads_only_from_the_media_hosts_within_the_cap() {
    let media = MockServer::start().await;
    let elsewhere = MockServer::start().await;
    serve(&media, "/media/gif/a.gif", GIF.to_vec(), 2).await;
    serve(&media, "/media/gif/big.gif", vec![7; 4096], 1).await;
    serve(&elsewhere, "/a.gif", GIF.to_vec(), 0).await;
    let dir = tempfile::tempdir().expect("dir");
    let http = MediaHttp::new();
    let cache = ImageCache::with_http(dir.path(), DEFAULT_MAX_MEM_BYTES, &http);
    http.set_media_hosts([&url(&media, "/media/")]);

    let bytes = cache
        .download_bytes(&url(&media, "/media/gif/a.gif"), 1024)
        .await
        .expect("the bytes");
    assert_eq!(bytes, GIF);
    // Not kept: a second download asks the server again (`expect(2)`).
    let again = cache
        .download_bytes(&url(&media, "/media/gif/a.gif"), 1024)
        .await
        .expect("the bytes");
    assert_eq!(again, GIF);

    assert!(matches!(
        cache.download_bytes(&url(&elsewhere, "/a.gif"), 1024).await,
        Err(ImageCacheError::NotAllowed)
    ));
    assert!(matches!(
        cache
            .download_bytes(&url(&media, "/media/gif/big.gif"), 1024)
            .await,
        Err(ImageCacheError::OverLimit(1024))
    ));
    assert!(matches!(
        cache
            .download_bytes(&Url::parse("file:///etc/passwd").expect("url"), 1024)
            .await,
        Err(ImageCacheError::UnsupportedScheme(_))
    ));
    // Nothing on disk.
    let kept = walk(dir.path());
    assert!(kept.is_empty(), "{kept:?}");
}

fn walk(dir: &std::path::Path) -> Vec<std::path::PathBuf> {
    let mut files = Vec::new();
    for entry in std::fs::read_dir(dir).into_iter().flatten().flatten() {
        let path = entry.path();
        if path.is_dir() {
            files.extend(walk(&path));
        } else {
            files.push(path);
        }
    }
    files
}
