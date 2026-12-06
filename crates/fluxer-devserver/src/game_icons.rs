//! Game icons (game icons spec §8, client plan Task 4): a server with the fork's
//! `feature/game-icons`, as far as a client sees it. It never imitates Steam: the server's
//! fetch from Steam is server-side and tested there; here a fixed table of made-up app ids
//! has made-up icons.
//!
//! A scenario's `[activity] game_icons = true` (with `presence_activities`) says what the
//! server is:
//!
//! - `features.game_icons: true` in the discovery document and `game_icons` in READY's
//!   `gateway_features`.
//! - An op 3 (or Identify) activity's `steam_app_id`, an integer 1 to 4,294,967,295, is
//!   taken: an id of [`TABLE`] with an icon publishes `icon: {source: "steam", hash}` to
//!   watchers; any other id publishes none; anything that is not such an integer drops the
//!   key only. The id itself is never republished, and a client-sent `icon` is always
//!   dropped. Without the flag the key is dropped, as an old gateway drops it.
//! - `POST /api/v1/game-icons/steam/lookup` `{"app_id": n}`, behind the session's token:
//!   `{"icon": {source, hash} | null}`; 400 for a bad id. Without the flag the route is
//!   unknown (404, as the real server answers when the feature is off).
//! - `{media}/game-icons/steam/<hash>.webp`, without a token as on the media proxy: the
//!   checked-in file of `fixtures/game-icons/` for a hash of [`TABLE`], verbatim, as
//!   `image/webp` with `Cache-Control: public, max-age=31536000`; 404 for any other name.
//!   `size` is accepted and ignored (the fixture icons are 32 px, as Steam's icons; the
//!   fixture cover is 128 px).
//! - The race (spec §6.7): app 1000003's lookup answers `null` and its file is 404 until 2 s
//!   after the first request for either, on the server's own clock, which a test moves on
//!   with [`GameIconsScript::advance_clock`](crate::GameIconsScript::advance_clock).
//! - Off the media host (client plan Task 9): app 1000008's file is a `302` to the same path
//!   on `localhost` at the request's port, `game-icons/steam/off-host.webp`, which a client
//!   that checks the host before following never asks for (the request log shows it).
//! - Covers (#1523): an icon of the table may carry `cover`, the hash of a 128 px picture
//!   beside it at `game-icons/steam/<cover>.webp`. App 1000001 ("Example Quest") has one,
//!   served from `fixtures/game-icons/q-cover.webp`; app 1000009 ("Example Glider") has one
//!   whose file always answers `500` (the client falls back to its icon); every other app
//!   has none (the icon alone, as an older server sends it).
//!
//! Simplifications: no 30-a-minute rate limit on the lookup, and a fixture presence is served
//! as written (only the game icons scenarios' fixtures carry `icon`).

use std::path::Path;
use std::sync::{Arc, Mutex, PoisonError};
use std::time::Duration;

use axum::extract::State;
use axum::http::header::{CACHE_CONTROL, CONTENT_TYPE, HOST, LOCATION};
use axum::http::{HeaderMap, StatusCode};
use axum::response::{IntoResponse, Response};
use axum::routing::post;
use axum::{Json, Router};
use serde_json::{Value, json};
use tokio::time::Instant;

use crate::Error;
use crate::chat::Refused;
use crate::http::{authorize_persona, refused};
use crate::scenario::World;

/// The discovery feature and the READY `gateway_features` entry.
pub(crate) const GAME_ICONS: &str = "game_icons";
/// How long the race icon is missing after its first request.
pub(crate) const RACE_DELAY: Duration = Duration::from_secs(2);

/// One made-up Steam app of the table.
#[derive(Clone, Copy, Debug)]
pub(crate) struct FixtureApp {
    pub(crate) app_id: u32,
    /// Its icon's hash and file in `fixtures/game-icons/`; `None`: a game without an icon.
    pub(crate) icon: Option<(&'static str, &'static str)>,
    /// Missing for [`RACE_DELAY`] after the first request (spec §6.7's race).
    pub(crate) race: bool,
    /// Its file is a redirect off the media host (its `icon` file name is unused).
    pub(crate) off_host: bool,
    /// Its cover picture (#1523).
    pub(crate) cover: Cover,
}

/// The cover picture of an app of the table (#1523).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Cover {
    /// None: the icon alone, as an older server sends it.
    None,
    /// This hash, served from this file of `fixtures/game-icons/`.
    Stored(&'static str, &'static str),
    /// This hash, whose file always answers `500`.
    Broken(&'static str),
}

impl Cover {
    fn hash(self) -> Option<&'static str> {
        match self {
            Self::None => None,
            Self::Stored(hash, _) | Self::Broken(hash) => Some(hash),
        }
    }
}

/// The made-up app ids and their icons (the hashes are fixed: the fixtures name them).
pub(crate) const TABLE: [FixtureApp; 9] = [
    // "Example Quest", a blue Q, with its cover picture (#1523), a large Q on blue.
    FixtureApp {
        cover: Cover::Stored(QUEST_COVER_HASH, "q-cover.webp"),
        ..app(1_000_001, Some(("3f9c0a7d12e4b8a6", "q.webp")))
    },
    // "Example Racer", a red R.
    app(1_000_002, Some(("5b2e81c4d09f3a77", "r.webp"))),
    // The race: stored a moment after its first play.
    FixtureApp {
        race: true,
        ..app(1_000_003, Some(("7d4a0c9e1b2f6385", "race.webp")))
    },
    // Faults the client refuses: over 128 KiB, not square, not WebP.
    app(1_000_004, Some(("9e13b7a5c2d40f68", "big.webp"))),
    app(1_000_005, Some(("a0c6e2f4b1d39857", "wide.webp"))),
    app(1_000_006, Some(("c3f1a9d7e5b20486", "not-webp.webp"))),
    // A Steam game without an icon.
    app(1_000_007, None),
    // An icon whose file redirects off the media host.
    FixtureApp {
        off_host: true,
        ..app(1_000_008, Some(("e8d6b4a2c0f19735", "")))
    },
    // "Example Glider", a teal G, whose cover picture's file always fails (#1523).
    FixtureApp {
        cover: Cover::Broken(GLIDER_COVER_HASH),
        ..app(1_000_009, Some(("4c8e2a6f0b1d3957", "g.webp")))
    },
];

/// "Example Quest"'s cover picture (#1523).
pub(crate) const QUEST_COVER_HASH: &str = "6a1e5c3b9d07f24e";
/// "Example Glider"'s cover picture, whose file always answers `500`.
pub(crate) const GLIDER_COVER_HASH: &str = "d2b0f8e6a4c13579";

/// Where the off-host redirect points, below the media path on `localhost`.
pub(crate) const OFF_HOST_TARGET: &str = "game-icons/steam/off-host.webp";

const fn app(app_id: u32, icon: Option<(&'static str, &'static str)>) -> FixtureApp {
    FixtureApp {
        app_id,
        icon,
        race: false,
        off_host: false,
        cover: Cover::None,
    }
}

fn by_id(app_id: u32) -> Option<&'static FixtureApp> {
    TABLE.iter().find(|app| app.app_id == app_id)
}

/// The icon a validated activity carries for `app_id`: the table's, the race's included
/// (the presence is validated after the store has it).
pub(crate) fn published_icon(app_id: u32) -> Option<Value> {
    let app = by_id(app_id)?;
    let (hash, _) = app.icon?;
    Some(icon_json(hash, app.cover))
}

/// `{source, hash}`, and `cover` when the app has one.
fn icon_json(hash: &str, cover: Cover) -> Value {
    let mut icon = json!({"source": "steam", "hash": hash});
    if let Some(cover) = cover.hash() {
        icon["cover"] = json!(cover);
    }
    icon
}

/// An activity entry's `steam_app_id`, when it is an integer 1 to 4,294,967,295.
pub(crate) fn valid_app_id(value: &Value) -> Option<u32> {
    u32::try_from(value.as_u64()?).ok().filter(|id| *id != 0)
}

/// The scenario's game icons: whether the server has them, the fixture files, the race's
/// clock.
#[derive(Debug)]
pub(crate) struct GameIcons {
    enabled: bool,
    /// The files of [`TABLE`], by hash.
    files: Vec<(&'static str, Arc<[u8]>)>,
    race: Mutex<Race>,
}

#[derive(Debug, Default)]
struct Race {
    /// When the race app was first asked for.
    first: Option<Instant>,
    /// How far a test moved the server's clock on.
    skew: Duration,
    /// Set once a test drives the clock: real time then stands still, so a slow machine
    /// cannot move the race on between a test's steps.
    frozen: Option<Instant>,
}

impl GameIcons {
    /// Reads the fixture files when `enabled`.
    pub(crate) fn load(fixtures_dir: &Path, enabled: bool) -> Result<Self, Error> {
        let mut files = Vec::new();
        if enabled {
            let covers = TABLE.iter().filter_map(|app| match app.cover {
                Cover::Stored(hash, file) => Some((hash, file)),
                Cover::None | Cover::Broken(_) => None,
            });
            for (hash, file) in TABLE
                .iter()
                .filter(|app| !app.off_host)
                .filter_map(|app| app.icon)
                .chain(covers)
            {
                let path = fixtures_dir.join("game-icons").join(file);
                let bytes = std::fs::read(&path).map_err(|source| Error::Read { path, source })?;
                files.push((hash, Arc::from(bytes)));
            }
        }
        Ok(Self {
            enabled,
            files,
            race: Mutex::new(Race::default()),
        })
    }

    /// Whether the server has game icons.
    pub(crate) fn enabled(&self) -> bool {
        self.enabled
    }

    /// Stops the race's clock following real time: from here only
    /// [`advance_clock`](Self::advance_clock) moves it.
    pub(crate) fn freeze_clock(&self) {
        let mut race = self.race.lock().unwrap_or_else(PoisonError::into_inner);
        race.frozen.get_or_insert_with(Instant::now);
    }

    /// Moves the race's clock on.
    pub(crate) fn advance_clock(&self, by: Duration) {
        let mut race = self.race.lock().unwrap_or_else(PoisonError::into_inner);
        race.skew = race.skew.saturating_add(by);
    }

    /// Whether `app` is stored now: always, but the race only from [`RACE_DELAY`] after
    /// its first request (which this is, when it is the first).
    fn stored(&self, app: &FixtureApp) -> bool {
        if !app.race {
            return true;
        }
        let mut race = self.race.lock().unwrap_or_else(PoisonError::into_inner);
        let now = race.frozen.unwrap_or_else(Instant::now) + race.skew;
        let first = *race.first.get_or_insert(now);
        now.saturating_duration_since(first) >= RACE_DELAY
    }

    /// The lookup's answer for `app_id`.
    fn lookup(&self, app_id: u32) -> Value {
        let icon = by_id(app_id)
            .filter(|app| self.stored(app))
            .and_then(|app| app.icon.map(|(hash, _)| icon_json(hash, app.cover)));
        json!({ "icon": icon })
    }

    /// The media file at `path` (below the media endpoint), when it is a game icon's.
    fn file(&self, path: &str) -> Option<Arc<[u8]>> {
        let name = path
            .strip_prefix("game-icons/steam/")?
            .strip_suffix(".webp")?;
        let app = TABLE.iter().find(|app| {
            app.icon.is_some_and(|(hash, _)| hash == name) || app.cover.hash() == Some(name)
        })?;
        if !self.stored(app) {
            return None;
        }
        self.files
            .iter()
            .find(|(hash, _)| *hash == name)
            .map(|(_, bytes)| Arc::clone(bytes))
    }
}

/// `{media}/game-icons/steam/<hash>.webp` on a server with game icons; `None` for any other
/// path, and for an unknown or missing icon (the media route's 404). The off-host icon is a
/// `302` to [`OFF_HOST_TARGET`] on `localhost` at the port of the request's `Host`.
pub(crate) fn media(world: &World, path: &str, headers: &HeaderMap) -> Option<Response> {
    if !world.game_icons.enabled() || !path.starts_with("game-icons/") {
        return None;
    }
    if is_off_host(path) {
        let port = headers
            .get(HOST)
            .and_then(|host| host.to_str().ok())
            .and_then(|host| host.rsplit_once(':'))
            .map_or("80", |(_, port)| port);
        let location = format!("http://localhost:{port}/media/{OFF_HOST_TARGET}");
        return Some((StatusCode::FOUND, [(LOCATION, location)]).into_response());
    }
    if is_broken_cover(path) {
        return Some(
            (
                StatusCode::INTERNAL_SERVER_ERROR,
                Json(json!({"code": "INTERNAL_SERVER_ERROR", "message": "Internal error"})),
            )
                .into_response(),
        );
    }
    let Some(bytes) = world.game_icons.file(path) else {
        return Some(
            (
                StatusCode::NOT_FOUND,
                Json(json!({"code": "NOT_FOUND", "message": "No such media file"})),
            )
                .into_response(),
        );
    };
    Some(
        (
            [
                (CONTENT_TYPE, "image/webp"),
                (CACHE_CONTROL, "public, max-age=31536000"),
            ],
            bytes.to_vec(),
        )
            .into_response(),
    )
}

/// Whether `path` is the file of a cover picture that always fails (#1523).
fn is_broken_cover(path: &str) -> bool {
    TABLE.iter().any(|app| match app.cover {
        Cover::Broken(hash) => path == format!("game-icons/steam/{hash}.webp"),
        Cover::None | Cover::Stored(..) => false,
    })
}

/// Whether `path` is the off-host app's icon file.
fn is_off_host(path: &str) -> bool {
    TABLE.iter().filter(|app| app.off_host).any(|app| {
        app.icon
            .is_some_and(|(hash, _)| path == format!("game-icons/steam/{hash}.webp"))
    })
}

/// The routes of a server with game icons.
pub(crate) fn routes() -> Router<Arc<World>> {
    Router::new().route("/api/v1/game-icons/steam/lookup", post(lookup))
}

/// `POST /game-icons/steam/lookup` `{"app_id": n}`.
async fn lookup(State(world): State<Arc<World>>, headers: HeaderMap, body: String) -> Response {
    if let Err(response) = authorize_persona(&world, &headers) {
        return response;
    }
    let app_id = serde_json::from_str::<Value>(&body)
        .ok()
        .and_then(|body| body.get("app_id").and_then(valid_app_id));
    match app_id {
        Some(app_id) => Json(world.game_icons.lookup(app_id)).into_response(),
        None => refused(Refused::form("app_id", "INVALID_FORMAT")),
    }
}
