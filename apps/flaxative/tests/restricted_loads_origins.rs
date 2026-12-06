//! The restricted loader's allow-list is every account's media hosts (member cosmetics plan,
//! Task 25; Decision 5, spec §6.4): with two devserver worlds signed in and the first one in
//! front, a banner on the second world's media host loads through the window's `ImageCache`,
//! which shares its `MediaHttp` (and so the hosts the runtime sets) with video playback, as
//! `main` wires them. An origin that is no account's media host is refused before any request.
//!
//! The worlds are the devserver's `multi` (`127.0.0.1` and `localhost`, each on its own port);
//! the client keeps its tokens in a `MemoryTokenStore`, starts on the first world and has the
//! fake voice room and sound devices: nothing here names the live instance or touches the
//! desktop.

#![cfg(feature = "devserver")]

use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::time::{Duration, Instant};

use flaxative::{ClientSnapshot, Config, Handle, Runtime, VoiceBackend};
use flaxative_audio::NullHost;
use flaxative_core::notif_settings::Clock;
use flaxative_core::{AccountKey, App, Auth, ClientAction, ClientEvent, CoreEvent, UserAction};
use flaxative_platform::media_source::MediaHttp;
use flaxative_platform::{
    DEFAULT_MAX_MEM_BYTES, ImageCache, ImageCacheError, MemoryTokenStore, Paths, TokenStore,
};
use flaxative_ui::images::{ImageLoader, RestrictedBytes, RestrictedKind};
use flaxative_voice::FakeRoom;
use fluxer_devserver::{DEMO_LOGIN, DEMO_PASSWORD, DevWorlds, OTHER_LOGIN};
use fluxer_proto::{Snowflake, Timestamp};
use secrecy::SecretString;
use tokio::sync::mpsc;
use url::Url;

/// "Forked" on the first world, "Elsewhere" on the second: one id, two guilds.
const FORKED: Snowflake = Snowflake(1_554_245_914_976_059_392);
/// The user `other` signs in as on the second world.
const OTHER_ID: Snowflake = Snowflake(1_554_290_000_000_000_001);
const STEP: Duration = Duration::from_secs(30);

fn fixtures() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).join("../../fixtures")
}

fn app_of(client: &ClientSnapshot, key: AccountKey) -> Option<&App> {
    client
        .accounts
        .iter()
        .find(|(listed, _)| *listed == key)
        .map(|(_, app)| &**app)
}

/// The account's live `READY` is in.
fn live(app: &App) -> bool {
    matches!(app.session.auth, Auth::LoggedIn { .. })
        && !app.stale
        && app.guilds.by_id.contains_key(&FORKED)
}

struct Rig {
    /// The UI's queue: the runtime stops when nobody holds it.
    _events: mpsc::Sender<CoreEvent>,
    handle: Handle,
    _home: tempfile::TempDir,
}

impl Rig {
    async fn send(&self, event: ClientEvent) {
        self.handle
            .client_events()
            .send(event)
            .await
            .expect("the runtime is running");
    }

    async fn wait_for(
        &self,
        what: &str,
        condition: impl Fn(&ClientSnapshot) -> bool,
    ) -> Arc<ClientSnapshot> {
        let mut snapshots = self.handle.client_snapshots();
        let snapshot = tokio::time::timeout(STEP, snapshots.wait_for(|client| condition(client)))
            .await
            .unwrap_or_else(|_| panic!("timed out waiting for: {what}"))
            .unwrap_or_else(|_| panic!("the runtime stopped while waiting for: {what}"));
        Arc::clone(&snapshot)
    }

    /// Signs in as `login` on `instance`: at the login screen for the `first` account,
    /// through "Add an account" for the other. Waits for its live `READY`; returns its key.
    async fn sign_in(&self, instance: &Url, login: &str, first: bool) -> AccountKey {
        let client = if first {
            self.wait_for("the login screen", |client| {
                client.accounts.is_empty() && client.adding.is_some()
            })
            .await
        } else {
            self.send(ClientEvent::Client(ClientAction::StartAdding {
                instance: Some(instance.clone()),
            }))
            .await;
            self.wait_for("an account being added", |client| client.adding.is_some())
                .await
        };
        let adding = client.adding.as_ref().map(|(key, _)| *key).expect("adding");
        for action in [
            UserAction::SetInstance(instance.clone()),
            UserAction::SubmitLogin {
                login: login.to_owned(),
                password: SecretString::from(DEMO_PASSWORD),
            },
        ] {
            self.send(ClientEvent::Account(adding, CoreEvent::User(action)))
                .await;
        }
        self.wait_for(&format!("{login} signed in"), |client| {
            client.adding.is_none() && app_of(client, adding).is_some_and(live)
        })
        .await;
        adding
    }
}

/// The picture media path of the devserver (`banners/{owner}/{hash}.webp`) on `world`'s media
/// endpoint: a 5:1 picture standing for a member banner (the cosmetics routes are Task 18's).
fn banner_on(instance: &Url) -> Url {
    instance
        .join(&format!("media/banners/{}/0123abcd.webp", OTHER_ID.0))
        .expect("a media URL")
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn allowed_hosts_are_every_accounts_media_hosts() {
    let worlds = DevWorlds::spawn(&fixtures(), "multi");
    let home = tempfile::tempdir().expect("temp dir");
    let tokens = Arc::new(MemoryTokenStore::new());
    let (room, _room) = FakeRoom::new();
    let (host, audio) = NullHost::new();
    let config = Config {
        update_feed_base: Some(worlds.first.update_feed().feed_base()),
        audio_null: true,
        ..Config::default()
    };
    // As `main` wires them: one `MediaHttp` for video playback and the window's image cache.
    let http = MediaHttp::new();
    let cache = ImageCache::with_http(
        home.path().join("window-cache"),
        DEFAULT_MAX_MEM_BYTES,
        &http,
    );
    let (events, _applied, handle) = Runtime::new(config, Paths::under(home.path()))
        .with_default_instance(worlds.first.instance_url.clone())
        .with_token_store(Arc::clone(&tokens) as Arc<dyn TokenStore>)
        .with_clock(Clock::Fixed(
            Timestamp::from_unix_millis(1_763_100_000_000).expect("a timestamp"),
        ))
        .with_voice_backend(VoiceBackend::paced_null(room, host, audio))
        .with_media_http(http.clone())
        .with_images(Arc::new(cache.clone()))
        .start();
    let rig = Rig {
        _events: events,
        handle,
        _home: home,
    };

    let second_banner = banner_on(&worlds.second.instance_url);
    // Before any account is signed in, no host is allowed: nothing is requested.
    let before = cache
        .get_restricted(&second_banner, RestrictedKind::NameplateStill)
        .await;
    assert!(
        matches!(before, Err(ImageCacheError::NotAllowed)),
        "{before:?}"
    );

    let first = rig
        .sign_in(&worlds.first.instance_url, DEMO_LOGIN, true)
        .await;
    let second = rig
        .sign_in(&worlds.second.instance_url, OTHER_LOGIN, false)
        .await;
    assert_ne!(first, second);
    rig.send(ClientEvent::Client(ClientAction::BringToFront(first)))
        .await;
    rig.wait_for("the first world's account in front", |client| {
        client.front == Some(first)
    })
    .await;

    // World 2's banner loads while world 1 is in front (the runtime sets the hosts as the
    // accounts' discovery documents arrive, so allow it a moment).
    let loader: Arc<dyn ImageLoader> = Arc::new(cache.clone());
    let deadline = Instant::now() + STEP;
    let found = loop {
        match loader
            .load_restricted(second_banner.clone(), RestrictedKind::NameplateStill)
            .await
        {
            Ok(found) => break found,
            Err(error) if Instant::now() < deadline => {
                let _ = error;
                tokio::time::sleep(Duration::from_millis(100)).await;
            }
            Err(error) => panic!("world 2's banner did not load: {error}"),
        }
    };
    let RestrictedBytes::Image(image) = found else {
        panic!("a banner is an image");
    };
    assert!(image.first().is_some(), "a raster picture");
    // And world 1's own media host is allowed as well.
    cache
        .get_restricted(
            &banner_on(&worlds.first.instance_url),
            RestrictedKind::NameplateStill,
        )
        .await
        .expect("world 1's banner");

    // A host of one world with the other world's port is no account's media host.
    let mut crossed = second_banner.clone();
    crossed
        .set_port(worlds.first.instance_url.port())
        .expect("a port");
    let result = cache
        .get_restricted(&crossed, RestrictedKind::NameplateStill)
        .await;
    assert!(
        matches!(result, Err(ImageCacheError::NotAllowed)),
        "{result:?}"
    );
}
