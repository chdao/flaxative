//! The fake update feed (Text chat 74, update §7): what `--devserver` points the updater at.
//!
//! - `GET /_update/feed/{channel}.json`: a schema-1 manifest (update §3.2) generated when asked,
//!   with the real size and SHA-256 of the fake asset (`fixtures/updates/fake-update.sh`, built
//!   into the server), or what the [`UpdateScenario`] says instead. `stable` is never published
//!   (404), as before the first promotion.
//! - `GET /_update/assets/{name}`: the fake asset under each name the manifest gives it, with
//!   `Accept-Ranges: bytes`, an `ETag`, `206` + `Content-Range` for one `Range`, `If-Range`
//!   honoured, and `416` for a range it cannot serve.
//!
//! The client fakes its own build as [`FAKE_BUILD_VERSION`] with `--devserver`. Only the Linux
//! style flow (manifest, download, verify) is served; the Velopack feed of Windows is not faked
//! (it needs a real install).

use std::fmt;
use std::str::FromStr;
use std::sync::{Arc, Mutex, PoisonError};

use axum::extract::{Path, State};
use axum::http::header::{
    ACCEPT_RANGES, AUTHORIZATION, CACHE_CONTROL, CONTENT_RANGE, CONTENT_TYPE, COOKIE, ETAG,
    IF_RANGE, RANGE,
};
use axum::http::{HeaderMap, HeaderValue, StatusCode};
use axum::response::{IntoResponse, Response};
use axum::routing::get;
use axum::{Json, Router};
use serde_json::{Value, json};
use sha2::{Digest, Sha256};
use url::Url;

/// The release version the client fakes for its own build with `--devserver`.
pub const FAKE_BUILD_VERSION: &str = "2026.0101.1";
/// The version the [`UpdateScenario::Newer`] feed offers.
pub const NEWER_VERSION: &str = "2026.0101.2";
/// The version the [`UpdateScenario::Newest`] feed offers: published after [`NEWER_VERSION`].
pub const NEWEST_VERSION: &str = "2026.0101.3";

/// The fake asset: a small shell script that is never run.
const ASSET: &[u8] = include_bytes!("../fixtures/updates/fake-update.sh");
/// The commit every fake release names: never a prefix of a real build's.
const COMMIT: &str = "feedfacefeedfacefeedfacefeedfacefeedface";
const PUBLISHED_AT: &str = "2026-01-01T12:00:00Z";

/// What the feed offers.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum UpdateScenario {
    /// [`NEWER_VERSION`], with the asset's real SHA-256 (the default).
    #[default]
    Newer,
    /// [`NEWEST_VERSION`]: a release published after [`NEWER_VERSION`], for the updater's
    /// "always the newest" rules (#740).
    Newest,
    /// [`FAKE_BUILD_VERSION`]: up to date.
    Same,
    /// [`NEWER_VERSION`] with a SHA-256 that is not the asset's: every download fails its
    /// verification.
    BadSha,
    /// A `200` whose body is not JSON.
    Malformed,
    /// No release on any channel (404).
    None,
}

impl UpdateScenario {
    /// Every scenario, in the order `--update-scenario` lists them.
    pub const ALL: [UpdateScenario; 6] = [
        UpdateScenario::Newer,
        UpdateScenario::Newest,
        UpdateScenario::Same,
        UpdateScenario::BadSha,
        UpdateScenario::Malformed,
        UpdateScenario::None,
    ];

    /// The name `--update-scenario` takes.
    #[must_use]
    pub fn as_str(self) -> &'static str {
        match self {
            UpdateScenario::Newer => "newer",
            UpdateScenario::Newest => "newest",
            UpdateScenario::Same => "same",
            UpdateScenario::BadSha => "bad-sha",
            UpdateScenario::Malformed => "malformed",
            UpdateScenario::None => "none",
        }
    }
}

impl fmt::Display for UpdateScenario {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(self.as_str())
    }
}

/// The name is not one of [`UpdateScenario::ALL`].
#[derive(Clone, Debug, PartialEq, Eq, thiserror::Error)]
#[error("unknown update scenario `{0}` (newer, newest, same, bad-sha, malformed or none)")]
pub struct UnknownUpdateScenario(pub String);

impl FromStr for UpdateScenario {
    type Err = UnknownUpdateScenario;

    fn from_str(name: &str) -> Result<Self, Self::Err> {
        Self::ALL
            .into_iter()
            .find(|scenario| scenario.as_str() == name)
            .ok_or_else(|| UnknownUpdateScenario(name.to_owned()))
    }
}

/// One request the feed or an asset was asked for: whether it carried credentials, so tests
/// can tell that the updater never sends any. The path is kept; the server is local.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct UpdateRequest {
    /// `/_update/feed/nightly.json`, `/_update/assets/<name>`.
    pub path: String,
    /// An `Authorization` header was sent.
    pub authorization: bool,
    /// A `Cookie` header was sent.
    pub cookie: bool,
}

/// The fake feed of a running [`DevServer`](crate::DevServer): change what it offers, see what
/// was asked. Clones share the feed.
#[derive(Clone, Debug)]
pub struct UpdateFeed {
    inner: Arc<Feed>,
}

#[derive(Debug)]
struct Feed {
    /// `<instance>/_update/feed`.
    feed_base: Url,
    /// `<instance>/_update/`.
    root: Url,
    sha256: [u8; 32],
    state: Mutex<FeedState>,
}

#[derive(Debug, Default)]
struct FeedState {
    scenario: UpdateScenario,
    requests: Vec<UpdateRequest>,
    /// Asset downloads send their first bytes, then nothing more (a stalled connection).
    stall_assets: bool,
}

impl UpdateFeed {
    pub(crate) fn new(instance_url: &Url) -> Self {
        // Joining relative paths onto an `http://host:port/` base cannot fail.
        let root = instance_url.join("_update/").expect("a URL base");
        let feed_base = instance_url.join("_update/feed").expect("a URL base");
        Self {
            inner: Arc::new(Feed {
                feed_base,
                root,
                sha256: Sha256::digest(ASSET).into(),
                state: Mutex::new(FeedState::default()),
            }),
        }
    }

    /// The feed base the client is pointed at: `<instance>/_update/feed`; the channel files are
    /// `<base>/<channel>.json`.
    #[must_use]
    pub fn feed_base(&self) -> Url {
        self.inner.feed_base.clone()
    }

    /// What the feed offers now.
    #[must_use]
    pub fn scenario(&self) -> UpdateScenario {
        self.state().scenario
    }

    /// Changes what the feed offers from the next request on.
    pub fn set_scenario(&self, scenario: UpdateScenario) {
        self.state().scenario = scenario;
    }

    /// From the next request on, asset downloads send their first bytes and then stall
    /// (never finish, never fail), as a dead connection does.
    pub fn stall_assets(&self, stall: bool) {
        self.state().stall_assets = stall;
    }

    /// Every request to the feed and the assets so far, oldest first.
    #[must_use]
    pub fn requests(&self) -> Vec<UpdateRequest> {
        self.state().requests.clone()
    }

    fn state(&self) -> std::sync::MutexGuard<'_, FeedState> {
        self.inner
            .state
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
    }

    fn record(&self, path: String, headers: &HeaderMap) {
        self.state().requests.push(UpdateRequest {
            path,
            authorization: headers.contains_key(AUTHORIZATION),
            cookie: headers.contains_key(COOKIE),
        });
    }

    /// The asset names the manifest uses, one per platform.
    fn asset_names(version: &str) -> [(&'static str, String, &'static str); 2] {
        [
            (
                "linux-x86_64",
                format!("Flaxative-{version}-linux-x86_64.AppImage"),
                "appimage",
            ),
            (
                "windows-x86_64",
                format!("Flaxative-{version}-win-x64-Setup.exe"),
                "velopack",
            ),
        ]
    }

    fn manifest(&self, version: &str, sha256: &[u8; 32]) -> Value {
        let sha256 = hex(sha256);
        let mut assets = serde_json::Map::new();
        for (platform, name, kind) in Self::asset_names(version) {
            let url = self.inner.root.join(&format!("assets/{name}")).ok();
            assets.insert(
                platform.to_owned(),
                json!({
                    "name": name,
                    "url": url.map(String::from),
                    "sha256": sha256,
                    "size": ASSET.len(),
                    "kind": kind,
                }),
            );
        }
        json!({
            "schema": 1,
            "channel": "nightly",
            "version": version,
            "commit": COMMIT,
            "branch": "devserver",
            "published_at": PUBLISHED_AT,
            "notes_url": self.inner.root.join(&format!("notes/{version}")).ok().map(String::from),
            "minimum_version": null,
            "assets": assets,
        })
    }

    fn is_asset(&self, name: &str) -> bool {
        [NEWEST_VERSION, NEWER_VERSION, FAKE_BUILD_VERSION]
            .into_iter()
            .any(|version| {
                Self::asset_names(version)
                    .iter()
                    .any(|(_, known, _)| known == name)
            })
    }

    fn etag(&self) -> String {
        format!("\"{}\"", &hex(&self.inner.sha256)[..16])
    }
}

/// The routes of the fake feed, with their own state.
pub(crate) fn router(feed: UpdateFeed) -> Router {
    Router::new()
        .route("/_update/feed/{file}", get(channel_feed))
        .route("/_update/assets/{name}", get(asset))
        .route("/_update/notes/{version}", get(notes))
        .with_state(feed)
}

fn not_found() -> Response {
    (StatusCode::NOT_FOUND, "Not Found").into_response()
}

async fn channel_feed(
    State(feed): State<UpdateFeed>,
    Path(file): Path<String>,
    headers: HeaderMap,
) -> Response {
    feed.record(format!("/_update/feed/{file}"), &headers);
    if file != "nightly.json" {
        // `stable` is unpublished; anything else does not exist.
        return not_found();
    }
    let manifest = match feed.scenario() {
        UpdateScenario::Newer => feed.manifest(NEWER_VERSION, &feed.inner.sha256),
        UpdateScenario::Newest => feed.manifest(NEWEST_VERSION, &feed.inner.sha256),
        UpdateScenario::Same => feed.manifest(FAKE_BUILD_VERSION, &feed.inner.sha256),
        UpdateScenario::BadSha => {
            let mut wrong = feed.inner.sha256;
            wrong[0] ^= 0xff;
            feed.manifest(NEWER_VERSION, &wrong)
        }
        UpdateScenario::Malformed => {
            return (
                [(CONTENT_TYPE, "application/json")],
                "{\"schema\": 1, \"channel\": \"nightly\", \"version\": ",
            )
                .into_response();
        }
        UpdateScenario::None => return not_found(),
    };
    ([(CACHE_CONTROL, "no-cache")], Json(manifest)).into_response()
}

async fn notes(Path(version): Path<String>) -> Response {
    (
        [(CONTENT_TYPE, "text/plain; charset=utf-8")],
        format!("Fake release {version} of the devserver's update feed. Nothing new.\n"),
    )
        .into_response()
}

/// One satisfiable range of a file of `len` bytes: `bytes=a-b`, `bytes=a-` or `bytes=-n`.
fn parse_range(value: &str, len: usize) -> Option<(usize, usize)> {
    let spec = value.trim().strip_prefix("bytes=")?;
    if spec.contains(',') {
        return None;
    }
    let (start, end) = spec.split_once('-')?;
    let (start, end) = (start.trim(), end.trim());
    let (first, last) = if start.is_empty() {
        let suffix: usize = end.parse().ok()?;
        if suffix == 0 {
            return None;
        }
        (len.saturating_sub(suffix), len.checked_sub(1)?)
    } else {
        let first: usize = start.parse().ok()?;
        let last = if end.is_empty() {
            len.checked_sub(1)?
        } else {
            end.parse::<usize>().ok()?.min(len.checked_sub(1)?)
        };
        (first, last)
    };
    (first <= last && last < len).then_some((first, last))
}

async fn asset(
    State(feed): State<UpdateFeed>,
    Path(name): Path<String>,
    headers: HeaderMap,
) -> Response {
    feed.record(format!("/_update/assets/{name}"), &headers);
    if !feed.is_asset(&name) {
        return not_found();
    }
    let etag = feed.etag();
    if feed.state().stall_assets {
        let first: Result<axum::body::Bytes, std::io::Error> = Ok(axum::body::Bytes::from_static(
            &ASSET[..ASSET.len().min(16)],
        ));
        let stream = futures_util::stream::StreamExt::chain(
            futures_util::stream::once(std::future::ready(first)),
            futures_util::stream::pending(),
        );
        let mut response = (StatusCode::OK, axum::body::Body::from_stream(stream)).into_response();
        if let Ok(value) = HeaderValue::from_str(&etag) {
            response.headers_mut().insert(ETAG, value);
        }
        return response;
    }
    let common = |response: &mut Response| {
        let headers = response.headers_mut();
        headers.insert(ACCEPT_RANGES, HeaderValue::from_static("bytes"));
        if let Ok(value) = HeaderValue::from_str(&etag) {
            headers.insert(ETAG, value);
        }
        headers.insert(
            CONTENT_TYPE,
            HeaderValue::from_static("application/octet-stream"),
        );
    };
    let range = headers.get(RANGE).and_then(|value| value.to_str().ok());
    // `If-Range` with another validator: the whole file.
    let current = headers
        .get(IF_RANGE)
        .is_none_or(|value| value.as_bytes() == etag.as_bytes());
    let mut response = match range {
        Some(range) if current => match parse_range(range, ASSET.len()) {
            Some((first, last)) => {
                let mut response =
                    (StatusCode::PARTIAL_CONTENT, &ASSET[first..=last]).into_response();
                if let Ok(value) =
                    HeaderValue::from_str(&format!("bytes {first}-{last}/{}", ASSET.len()))
                {
                    response.headers_mut().insert(CONTENT_RANGE, value);
                }
                response
            }
            None => {
                let mut response = StatusCode::RANGE_NOT_SATISFIABLE.into_response();
                if let Ok(value) = HeaderValue::from_str(&format!("bytes */{}", ASSET.len())) {
                    response.headers_mut().insert(CONTENT_RANGE, value);
                }
                response
            }
        },
        _ => (StatusCode::OK, ASSET).into_response(),
    };
    common(&mut response);
    response
}

fn hex(bytes: &[u8]) -> String {
    use std::fmt::Write as _;
    bytes.iter().fold(String::new(), |mut out, byte| {
        let _ = write!(out, "{byte:02x}");
        out
    })
}

#[cfg(test)]
mod tests {
    use super::parse_range;

    #[test]
    fn ranges_parse_like_rfc_9110() {
        assert_eq!(parse_range("bytes=0-9", 100), Some((0, 9)));
        assert_eq!(parse_range("bytes=90-", 100), Some((90, 99)));
        assert_eq!(parse_range("bytes=90-500", 100), Some((90, 99)));
        assert_eq!(parse_range("bytes=-10", 100), Some((90, 99)));
        for bad in [
            "bytes=100-",
            "bytes=-0",
            "bytes=5-4",
            "bytes=a-b",
            "bytes=0-1,4-5",
            "0-1",
        ] {
            assert_eq!(parse_range(bad, 100), None, "{bad}");
        }
    }
}
