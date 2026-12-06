//! End to end: the client logged in to an in-process `DevServer` (`basic` scenario) loads
//! the signed-in user's avatar and the guild's animated icon from the devserver's media
//! paths, through the real `ImageCache`, and they reach what the main screen draws.

#![cfg(feature = "devserver")]

use std::sync::Arc;
use std::time::Duration;

use flaxative::{Config, Runtime};
use flaxative_core::{App, Auth, Avatar};
use flaxative_platform::{DEFAULT_MAX_MEM_BYTES, ImageCache, Paths};
use flaxative_ui::Local;
use flaxative_ui::images::{ImageLoader, LoadedImage};
use flaxative_ui::screens::main::{self, media};
use flaxative_ui::widgets::avatar;
use fluxer_proto::Snowflake;

/// The "Forked" guild of `fixtures/gateway/ready.json`, whose icon is animated.
const GUILD: Snowflake = Snowflake(1_554_245_914_976_059_392);
const STEP: Duration = Duration::from_secs(30);

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn avatar_and_animated_guild_icon_come_from_the_devserver() {
    let dir = tempfile::tempdir().expect("temp dir");
    let config = Config {
        devserver: Some("basic".to_owned()),
        ..Config::default()
    };
    let (_events, _applied, handle) =
        Runtime::new(config, Paths::under(&dir.path().join("home"))).start();
    let ready = |app: &App| {
        matches!(app.session.auth, Auth::LoggedIn { .. })
            && app.guilds.by_id.contains_key(&GUILD)
            && app.session.user().is_some()
    };
    let mut snapshots = handle.snapshots();
    let app = tokio::time::timeout(STEP, snapshots.wait_for(|app| ready(app)))
        .await
        .expect("logged in in time")
        .expect("the runtime is running")
        .clone();

    // What the main screen wants with the guild's rail item hovered: its icon plays.
    let model = main::model(&app);
    let mut local = Local::default();
    local.media.hover(media::Hovered::Guild(GUILD));
    let (still, animated) = media::wanted(&model, &app, &local);
    // Every URL is on the devserver's media endpoint (loopback), at the real path shapes;
    // the hover bar's quick reactions (Text chat 29) add Unicode emoji from its Twemoji route.
    for url in still.iter().chain(&animated) {
        assert!(
            matches!(url.host_str(), Some("127.0.0.1" | "localhost")),
            "{url} is the devserver's"
        );
        assert!(
            url.path().starts_with("/media/") || url.path().starts_with("/emoji/"),
            "{url}"
        );
    }

    // On the account's media hosts, as `main` wires the cache (#1497).
    let http = flaxative_platform::media_source::MediaHttp::new();
    let endpoints = app.session.endpoints.as_ref().expect("the endpoints");
    let hosts: Vec<url::Url> = [&endpoints.media, &endpoints.static_cdn]
        .into_iter()
        .filter_map(|endpoint| url::Url::parse(endpoint).ok())
        .collect();
    http.set_media_hosts(&hosts);
    let cache = ImageCache::with_http(dir.path().join("cache"), DEFAULT_MAX_MEM_BYTES, &http);
    let loader: Arc<dyn ImageLoader> = Arc::new(cache);
    for url in still.iter().chain(&animated) {
        let image = loader
            .load(url.clone())
            .await
            .unwrap_or_else(|error| panic!("{url}: {error}"));
        local.media.images.insert(url.clone(), image);
    }

    // The guild icon: both variants loaded, the animated one an animation, and the rail
    // draws a frame of it while hovered.
    let icon = model.guilds[0].icon.clone().expect("the guild has an icon");
    let animated_url = icon.animated.clone().expect("an `a_` icon");
    assert!(animated.contains(&animated_url));
    let picture = local
        .media
        .images
        .picture(&animated_url)
        .expect("the animated icon loaded");
    assert!(
        picture.is_animated(),
        "the devserver served an animated WebP"
    );
    assert!(
        !local
            .media
            .images
            .picture(&icon.still)
            .expect("the still icon loaded")
            .is_animated()
    );
    assert!(local.media.image(&icon, media::Animate::Hovered).is_some());

    // The user area's avatar: the signed-in user's own picture.
    let Avatar::Remote(_) = &model.user.avatar else {
        panic!("the signed-in user has an avatar in the fixtures");
    };
    assert!(matches!(
        local.media.avatar(&model.user.avatar, media::Animate::No),
        avatar::Source::Image(_)
    ));

    // The same through the trait the window uses, for a direct still request.
    let direct = loader.load(icon.still.clone()).await.expect("still icon");
    assert!(matches!(direct, LoadedImage::Still(_)));

    handle.shutdown().await;
}
