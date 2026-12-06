//! The fake update feed (Text chat 74, update §7): `GET /_update/feed/{channel}.json` and
//! `GET /_update/assets/{name}` with `Range` support, and the scenarios that change what the
//! feed offers. Manifests go through `fluxer_proto::update::parse_manifest`, as the client
//! reads them. Nothing here leaves the loopback interface.

use std::path::PathBuf;

use fluxer_devserver::{DevServer, FAKE_BUILD_VERSION, NEWER_VERSION, UpdateScenario};
use fluxer_proto::update::{Channel, Manifest, ManifestError, PlatformKey, parse_manifest};
use reqwest::StatusCode;
use reqwest::header::{ACCEPT_RANGES, CONTENT_RANGE, ETAG, IF_RANGE, RANGE};
use sha2::{Digest, Sha256};
use url::Url;

fn fixtures() -> PathBuf {
    PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../../fixtures")
}

fn spawn() -> DevServer {
    DevServer::spawn(&fixtures(), "basic")
}

fn feed_url(server: &DevServer, channel: Channel) -> Url {
    let base = server.update_feed().feed_base();
    Url::parse(&format!(
        "{}/{channel}.json",
        base.as_str().trim_end_matches('/')
    ))
    .expect("feed url")
}

async fn get(url: &Url) -> reqwest::Response {
    reqwest::get(url.clone())
        .await
        .expect("the devserver answers")
}

async fn manifest(server: &DevServer, channel: Channel) -> Result<Manifest, ManifestError> {
    let url = feed_url(server, channel);
    let response = get(&url).await;
    assert_eq!(response.status(), StatusCode::OK);
    let body = response.bytes().await.expect("body");
    parse_manifest(&body, &url, channel)
}

/// The Linux asset of `manifest` (every platform has one; they share the bytes).
fn linux_asset(manifest: &Manifest) -> &fluxer_proto::update::Asset {
    manifest
        .asset_for(&PlatformKey::LinuxX86_64)
        .expect("a linux asset")
}

#[tokio::test]
async fn feed_serves_a_manifest_with_the_assets_real_sha256() {
    let server = spawn();
    assert_eq!(server.update_feed().scenario(), UpdateScenario::Newer);
    let manifest = manifest(&server, Channel::Nightly)
        .await
        .expect("a valid manifest");
    assert_eq!(manifest.version.to_string(), NEWER_VERSION);
    assert!(manifest.version > FAKE_BUILD_VERSION.parse().expect("version"));
    assert!(
        manifest.asset_for(&PlatformKey::WindowsX86_64).is_some(),
        "both platforms are offered"
    );

    let asset = linux_asset(&manifest);
    let response = get(&asset.url).await;
    assert_eq!(response.status(), StatusCode::OK);
    assert_eq!(
        response.headers().get(ACCEPT_RANGES).map(|v| v.as_bytes()),
        Some(&b"bytes"[..])
    );
    assert!(response.headers().contains_key(ETAG));
    let bytes = response.bytes().await.expect("asset");
    assert_eq!(bytes.len() as u64, asset.size);
    let digest: [u8; 32] = Sha256::digest(&bytes).into();
    assert_eq!(
        digest, asset.sha256,
        "the manifest carries the asset's real SHA-256"
    );

    // The feed was asked twice and the asset once, never with credentials.
    let requests = server.update_feed().requests();
    assert_eq!(requests.len(), 2);
    assert!(
        requests
            .iter()
            .all(|request| !request.authorization && !request.cookie)
    );
}

#[tokio::test]
async fn asset_supports_ranges() {
    let server = spawn();
    let manifest = manifest(&server, Channel::Nightly).await.expect("manifest");
    let asset = linux_asset(&manifest);
    let full = get(&asset.url).await;
    let etag = full.headers().get(ETAG).cloned().expect("etag");
    let full = full.bytes().await.expect("asset");
    let client = reqwest::Client::new();

    let response = client
        .get(asset.url.clone())
        .header(RANGE, "bytes=10-19")
        .send()
        .await
        .expect("answer");
    assert_eq!(response.status(), StatusCode::PARTIAL_CONTENT);
    assert_eq!(
        response
            .headers()
            .get(CONTENT_RANGE)
            .map(|v| v.to_str().expect("ascii").to_owned()),
        Some(format!("bytes 10-19/{}", full.len()))
    );
    assert_eq!(response.bytes().await.expect("body"), full.slice(10..20));

    // An open range with the right validator: the rest of the file.
    let response = client
        .get(asset.url.clone())
        .header(RANGE, "bytes=100-")
        .header(IF_RANGE, etag)
        .send()
        .await
        .expect("answer");
    assert_eq!(response.status(), StatusCode::PARTIAL_CONTENT);
    assert_eq!(response.bytes().await.expect("body"), full.slice(100..));

    // A validator of another file: the whole file, from the start.
    let response = client
        .get(asset.url.clone())
        .header(RANGE, "bytes=100-")
        .header(IF_RANGE, "\"something-else\"")
        .send()
        .await
        .expect("answer");
    assert_eq!(response.status(), StatusCode::OK);
    assert_eq!(response.bytes().await.expect("body"), full);
}

#[tokio::test]
async fn bad_range_is_416() {
    let server = spawn();
    let manifest = manifest(&server, Channel::Nightly).await.expect("manifest");
    let asset = linux_asset(&manifest);
    let client = reqwest::Client::new();
    for range in [
        format!("bytes={}-", asset.size),
        "bytes=abc".to_owned(),
        "bytes=20-10".to_owned(),
        "items=0-1".to_owned(),
    ] {
        let response = client
            .get(asset.url.clone())
            .header(RANGE, &range)
            .send()
            .await
            .expect("answer");
        assert_eq!(
            response.status(),
            StatusCode::RANGE_NOT_SATISFIABLE,
            "{range}"
        );
        assert_eq!(
            response
                .headers()
                .get(CONTENT_RANGE)
                .map(|v| v.to_str().expect("ascii").to_owned()),
            Some(format!("bytes */{}", asset.size)),
            "{range}"
        );
    }
    // An asset the feed does not name.
    let unknown = asset
        .url
        .join("Flaxative-9999.0101.1.AppImage")
        .expect("url");
    assert_eq!(get(&unknown).await.status(), StatusCode::NOT_FOUND);
}

#[tokio::test]
async fn scenarios_change_the_feed() {
    let server = spawn();
    let feed = server.update_feed();
    let real = linux_asset(&manifest(&server, Channel::Nightly).await.expect("manifest")).sha256;

    feed.set_scenario(UpdateScenario::Same);
    let same = manifest(&server, Channel::Nightly).await.expect("manifest");
    assert_eq!(same.version.to_string(), FAKE_BUILD_VERSION);

    feed.set_scenario(UpdateScenario::BadSha);
    let bad = manifest(&server, Channel::Nightly).await.expect("manifest");
    assert_eq!(bad.version.to_string(), NEWER_VERSION);
    assert_ne!(linux_asset(&bad).sha256, real);

    feed.set_scenario(UpdateScenario::Malformed);
    assert!(matches!(
        manifest(&server, Channel::Nightly).await,
        Err(ManifestError::Json(_))
    ));

    feed.set_scenario(UpdateScenario::None);
    assert_eq!(
        get(&feed_url(&server, Channel::Nightly)).await.status(),
        StatusCode::NOT_FOUND
    );

    // The names the command line takes.
    for scenario in UpdateScenario::ALL {
        assert_eq!(scenario.as_str().parse::<UpdateScenario>(), Ok(scenario));
    }
    assert!("sideways".parse::<UpdateScenario>().is_err());
}

#[tokio::test]
async fn stable_feed_is_404() {
    let server = spawn();
    for scenario in UpdateScenario::ALL {
        server.update_feed().set_scenario(scenario);
        assert_eq!(
            get(&feed_url(&server, Channel::Stable)).await.status(),
            StatusCode::NOT_FOUND,
            "{scenario}"
        );
    }
}
