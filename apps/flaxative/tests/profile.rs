//! End to end: the client logged in to an in-process `DevServer` (`basic` scenario); a click
//! on a member opens the profile popout, the runtime fetches `GET /users/{id}/profile` from
//! the devserver, and the popout's view model has the member's banner, whose picture the
//! real `ImageCache` loads from the devserver. "Message" then creates the DM with a user who
//! has none and selects it.

#![cfg(feature = "devserver")]

use std::sync::Arc;
use std::time::Duration;

use flaxative::{Config, Runtime};
use flaxative_core::selectors::profile::{self, ProfileLoad};
use flaxative_core::{Auth, CoreEvent, ProfileAnchor, UserAction};
use flaxative_platform::{DEFAULT_MAX_MEM_BYTES, ImageCache, Paths};
use flaxative_ui::Local;
use flaxative_ui::images::ImageLoader;
use flaxative_ui::screens::main::{self, media};
use fluxer_proto::Snowflake;

const GUILD: Snowflake = Snowflake(1_554_245_914_976_059_392);
const ADA: Snowflake = Snowflake(1_554_240_000_000_000_002);
const RELAY: Snowflake = Snowflake(1_554_240_000_000_000_003);
const STEP: Duration = Duration::from_secs(30);

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn clicking_a_member_fetches_and_shows_their_profile_with_its_banner() {
    let dir = tempfile::tempdir().expect("temp dir");
    let config = Config {
        devserver: Some("basic".to_owned()),
        ..Config::default()
    };
    let (events, _applied, handle) =
        Runtime::new(config, Paths::under(&dir.path().join("home"))).start();
    let mut snapshots = handle.snapshots();
    let app = tokio::time::timeout(
        STEP,
        snapshots.wait_for(|app| {
            matches!(app.session.auth, Auth::LoggedIn { .. })
                && app.guilds.by_id.contains_key(&GUILD)
        }),
    )
    .await
    .expect("logged in in time")
    .expect("the runtime is running")
    .clone();

    // The click, as `main::update` turns a member list row's into an action (the UI's own
    // tests cover that step): ada's row at the window's right edge.
    let mut local = Local::default();
    drop(app);
    events
        .send(CoreEvent::User(UserAction::OpenProfile {
            user_id: ADA,
            guild_id: Some(GUILD),
            anchor: ProfileAnchor {
                x: 1024.0,
                y: 132.0,
                width: 248.0,
                height: 40.0,
            },
        }))
        .await
        .expect("queued");

    let app = tokio::time::timeout(
        STEP,
        snapshots.wait_for(|app| {
            profile::popout(app).is_some_and(|popout| popout.load == ProfileLoad::Loaded)
        }),
    )
    .await
    .expect("the profile arrived in time")
    .expect("the runtime is running")
    .clone();
    let popout = profile::popout(&app).expect("open");
    assert_eq!(popout.user_id, ADA);
    assert_eq!(popout.anchor.x, 1024.0);
    assert_eq!(popout.pronouns.as_deref(), Some("she/her"));
    assert_eq!(
        popout.bio.as_deref(),
        Some("Gateway and reconnects in this community.")
    );
    let banner = popout.banner.clone().expect("ada's member banner");
    assert!(
        banner
            .still
            .path()
            .ends_with("/media/guilds/1554245914976059392/users/1554240000000000002/banners/4f1e8a2d6c3b7095.webp"),
        "{}",
        banner.still
    );

    // The screen wants it, and the real cache loads it from the devserver.
    let (still, _) = media::wanted(&main::model(&app), &app, &local);
    assert!(still.contains(&banner.still));
    // On the account's media hosts, as `main` wires the cache (#1497).
    let http = flaxative_platform::media_source::MediaHttp::new();
    let endpoints = app.session.endpoints.as_ref().expect("the endpoints");
    let hosts: Vec<url::Url> = [&endpoints.media, &endpoints.static_cdn]
        .into_iter()
        .filter_map(|endpoint| url::Url::parse(endpoint).ok())
        .collect();
    http.set_media_hosts(&hosts);
    let cache: Arc<dyn ImageLoader> = Arc::new(ImageCache::with_http(
        dir.path().join("cache"),
        DEFAULT_MAX_MEM_BYTES,
        &http,
    ));
    let picture = cache.load(banner.still.clone()).await.expect("the banner");
    local.media.images.insert(banner.still.clone(), picture);
    assert!(
        local
            .media
            .image(&banner, media::profile_banner_animates(&app, &local.media))
            .is_some()
    );

    // "Message" to relay, who has no DM yet: the devserver creates it and the client opens it.
    events
        .send(CoreEvent::User(UserAction::MessageUser {
            user_id: RELAY,
            confirmed: false,
        }))
        .await
        .expect("queued");
    let app = tokio::time::timeout(
        STEP,
        snapshots.wait_for(|app| {
            app.ui.selected_guild.is_none()
                && app.ui.selected_channel.is_some_and(|channel| {
                    app.channels.by_id.get(&channel).is_some_and(|dm| {
                        dm.recipients.first().is_some_and(|user| user.id == RELAY)
                    })
                })
        }),
    )
    .await
    .expect("the DM opened in time")
    .expect("the runtime is running")
    .clone();
    assert!(profile::popout(&app).is_none());

    handle.shutdown().await;
}
