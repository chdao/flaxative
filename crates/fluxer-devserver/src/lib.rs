//! Fluxer dev/test fixture server: REST + gateway from recorded fixtures
//!
//! See `README.md` in this crate for what it does, how to use it and what it depends on.
//!
//! [`DevServer::spawn`] starts an HTTP + WebSocket server on an ephemeral loopback port that
//! answers like a Fluxer instance, from the files under `fixtures/` and a scenario
//! (`fixtures/scenarios/<name>.toml`). The client crates talk to it unchanged.
//! [`DevWorlds::spawn`] starts two such servers, two instances on two origins, for the client's
//! several accounts.

mod account;
mod admin;
mod chat;
mod cosmetics;
mod data_requests;
mod forgot;
mod forums;
mod game_icons;
mod gateway;
mod gifs;
mod guild_channels;
mod guild_settings;
mod guild_tags;
mod handoff;
mod http;
pub mod images;
mod invites;
mod member_list;
mod member_profile;
mod message_retention;
mod moderation;
mod permissions;
mod personal_nameplates;
mod personas;
mod presence;
mod profile_edit;
mod profiles;
mod recovery;
mod registration;
mod reports;
mod request_log;
mod scenario;
mod search;
mod settings;
mod shell;
mod social;
mod sudo;
mod templates;
mod unread_counts;
mod updates;
mod uploads;
mod username_helpers;
mod voice;
mod worlds;

use std::net::{Ipv4Addr, SocketAddr};
use std::path::{Path, PathBuf};
use std::sync::Arc;

use fluxer_proto::gateway::MemberListRange;
use fluxer_proto::{Snowflake, UserStatus};
use tokio::sync::watch;
use tokio::task::JoinHandle;
use url::Url;

pub use crate::account::totp_code;
pub use crate::admin::{AdminScriptError, AdminStep, RecordedRequest};
pub use crate::chat::{ChatScriptError, ChatStep};
pub use crate::cosmetics::CosmeticsScriptError;
pub use crate::handoff::PASSKEY_LOGIN;
use crate::personas::TokenRegistry;
pub use crate::presence::{ActivityScriptError, ActivityStep};
pub use crate::profile_edit::ProfileScriptError;
pub use crate::recovery::{COMMON_PASSWORD, RECOVERY_KEY, RESET_TOKEN, RESET_TOKEN_MFA};
pub use crate::request_log::{AuthSeen, RequestLog, SeenRequest};
use crate::scenario::World;
pub use crate::settings::SettingsScriptError;
pub use crate::templates::{
    PARTIAL_NAME, REFUSED_NAME, TEMPLATE_PATH, dangerous_template, hostile_template,
};
pub use crate::updates::{
    FAKE_BUILD_VERSION, NEWER_VERSION, NEWEST_VERSION, UnknownUpdateScenario, UpdateFeed,
    UpdateRequest, UpdateScenario,
};
pub use crate::voice::{
    FakeModes, LiveCamera, LiveStream, LocalAudioInput, LocalDevices, LocalVideoDevice,
    VoiceScriptError, VoiceStep,
};
pub use crate::worlds::DevWorlds;

/// `login` of the account that signs in directly.
pub const DEMO_LOGIN: &str = "demo";
/// Password of every account.
pub const DEMO_PASSWORD: &str = "demo";
/// `login` of the second persona of the first world in scenarios that have it (`multi`): another
/// user of the same instance.
pub const SECOND_LOGIN: &str = "demo2";
/// `login` of the user of the second world of [`DevWorlds`] (`multi_second`).
pub const OTHER_LOGIN: &str = "other";
/// `login` of the account that is asked for a second factor.
pub const MFA_LOGIN: &str = "mfa";
/// The TOTP code that completes the [`MFA_LOGIN`] login.
pub const MFA_CODE: &str = "000000";

/// Why a [`DevServer`] could not be started.
#[derive(Debug, thiserror::Error)]
pub enum Error {
    /// A fixture or scenario file could not be read (a scenario that does not exist ends up
    /// here, with its path).
    #[error("cannot read {path}: {source}", path = path.display())]
    Read {
        /// The file.
        path: PathBuf,
        /// What the operating system said.
        #[source]
        source: std::io::Error,
    },
    /// A fixture is not JSON, or not the JSON the protocol types expect.
    #[error("{path}: {source}", path = path.display())]
    Json {
        /// The file.
        path: PathBuf,
        /// What `serde_json` rejected.
        #[source]
        source: serde_json::Error,
    },
    /// The scenario file is not a valid scenario.
    #[error("{path}: {source}", path = path.display())]
    Scenario {
        /// The file.
        path: PathBuf,
        /// What `toml` rejected.
        #[source]
        source: Box<toml::de::Error>,
    },
    /// A fixture or scenario is well-formed but cannot be served.
    #[error("{path}: {reason}", path = path.display())]
    Fixture {
        /// The file.
        path: PathBuf,
        /// What is wrong with it.
        reason: String,
    },
    /// No loopback port could be bound.
    #[error("cannot listen on the loopback interface: {0}")]
    Bind(#[source] std::io::Error),
    /// [`DevServer::spawn`] was called outside a tokio runtime.
    #[error("the devserver must be started inside a tokio runtime")]
    NoRuntime,
}

/// The host a [`DevServer`] is reached at. Both listen on `127.0.0.1`; only the name in the
/// URL differs, so two servers differ in host as well as port (spec §11).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum WorldHost {
    /// `http://127.0.0.1:<port>/`.
    Loopback,
    /// `http://localhost:<port>/`.
    Localhost,
}

impl WorldHost {
    /// The host of the server's URL.
    #[must_use]
    pub fn name(self) -> &'static str {
        match self {
            WorldHost::Loopback => "127.0.0.1",
            WorldHost::Localhost => "localhost",
        }
    }
}

/// A running fixture server. Dropping it stops the server and its gateway sessions.
#[derive(Debug)]
pub struct DevServer {
    /// Base URL of the instance, `http://127.0.0.1:<port>/` (`http://localhost:<port>/` for a
    /// [`WorldHost::Localhost`] server): what the client takes as its instance
    /// (`ApiClient::new`, `FLUXER_INSTANCE`).
    pub instance_url: Url,
    world: Arc<World>,
    updates: UpdateFeed,
    task: JoinHandle<()>,
    /// Dropped with the server; every gateway session watches it.
    _shutdown: watch::Sender<()>,
}

impl DevServer {
    /// Starts a server for `scenario` (`<fixtures_dir>/scenarios/<scenario>.toml`) on an
    /// ephemeral loopback port. Must be called inside a tokio runtime.
    ///
    /// # Panics
    ///
    /// If the fixtures cannot be loaded or no port can be bound; this is a development and
    /// test tool, and a server that silently serves nothing would only hide the mistake. Use
    /// [`DevServer::try_spawn`] to handle the error instead.
    #[must_use]
    pub fn spawn(fixtures_dir: &Path, scenario: &str) -> DevServer {
        match Self::try_spawn(fixtures_dir, scenario) {
            Ok(server) => server,
            Err(error) => panic!("fluxer-devserver could not start: {error}"),
        }
    }

    /// [`DevServer::spawn`], reporting failures instead of panicking.
    pub fn try_spawn(fixtures_dir: &Path, scenario: &str) -> Result<DevServer, Error> {
        Self::try_spawn_on(fixtures_dir, scenario, WorldHost::Loopback)
    }

    /// [`DevServer::spawn`] at `host`.
    ///
    /// # Panics
    ///
    /// As [`DevServer::spawn`].
    #[must_use]
    pub fn spawn_on(fixtures_dir: &Path, scenario: &str, host: WorldHost) -> DevServer {
        match Self::try_spawn_on(fixtures_dir, scenario, host) {
            Ok(server) => server,
            Err(error) => panic!("fluxer-devserver could not start: {error}"),
        }
    }

    /// [`DevServer::spawn_on`], reporting failures instead of panicking.
    pub fn try_spawn_on(
        fixtures_dir: &Path,
        scenario: &str,
        host: WorldHost,
    ) -> Result<DevServer, Error> {
        Self::try_spawn_with(fixtures_dir, scenario, host, TokenRegistry::default())
    }

    /// [`DevServer::try_spawn`] on the loopback `port` (`0`: an ephemeral one). A test that
    /// restarts the client against the same instance starts the second server on the first
    /// one's port, since the port is part of the instance URL. For tests.
    #[doc(hidden)]
    pub fn try_spawn_on_port(
        fixtures_dir: &Path,
        scenario: &str,
        port: u16,
    ) -> Result<DevServer, Error> {
        Self::try_spawn_at(
            fixtures_dir,
            scenario,
            WorldHost::Loopback,
            TokenRegistry::default(),
            port,
        )
    }

    /// A server whose tokens are known to every server of `tokens` (the worlds of a
    /// [`DevWorlds`]).
    pub(crate) fn try_spawn_with(
        fixtures_dir: &Path,
        scenario: &str,
        host: WorldHost,
        tokens: TokenRegistry,
    ) -> Result<DevServer, Error> {
        Self::try_spawn_at(fixtures_dir, scenario, host, tokens, 0)
    }

    /// [`DevServer::try_spawn_with`] on the loopback `port` (`0`: an ephemeral one).
    pub(crate) fn try_spawn_at(
        fixtures_dir: &Path,
        scenario: &str,
        host: WorldHost,
        tokens: TokenRegistry,
        port: u16,
    ) -> Result<DevServer, Error> {
        let runtime = tokio::runtime::Handle::try_current().map_err(|_| Error::NoRuntime)?;

        // `localhost` is bound as `127.0.0.1`: only the URL keeps the name.
        let listener = std::net::TcpListener::bind(SocketAddr::from((Ipv4Addr::LOCALHOST, port)))
            .map_err(Error::Bind)?;
        listener.set_nonblocking(true).map_err(Error::Bind)?;
        let address = listener.local_addr().map_err(Error::Bind)?;
        let instance_url = Url::parse(&format!("http://{}:{}/", host.name(), address.port()))
            .map_err(|error| {
                Error::Bind(std::io::Error::new(std::io::ErrorKind::InvalidInput, error))
            })?;

        let (shutdown, shutdown_rx) = watch::channel(());
        let world = World::load(fixtures_dir, scenario, &instance_url, shutdown_rx, tokens)?;
        let world = Arc::new(world);
        let updates = UpdateFeed::new(&instance_url);
        let router = http::router(Arc::clone(&world), updates.clone());

        let _guard = runtime.enter();
        World::start_presence_relay(&world);
        let listener = tokio::net::TcpListener::from_std(listener).map_err(Error::Bind)?;
        let task = runtime.spawn(async move {
            if let Err(error) = axum::serve(listener, router).await {
                tracing::error!(%error, "fluxer-devserver stopped");
            }
        });
        tracing::info!(%instance_url, scenario, "fluxer-devserver listening");

        Ok(DevServer {
            instance_url,
            world,
            updates,
            task,
            _shutdown: shutdown,
        })
    }

    /// The fake update feed (`/_update/feed`, `/_update/assets`): what it offers
    /// ([`UpdateScenario`], `newer` by default) and what it was asked.
    #[must_use]
    pub fn update_feed(&self) -> UpdateFeed {
        self.updates.clone()
    }

    /// Every request this server received so far, with whether its token was
    /// this server's, another world's or nobody's ([`AuthSeen`]). Gateway `IDENTIFY`s and
    /// `RESUME`s are there as path `/gateway`. No token is stored.
    #[must_use]
    pub fn request_log(&self) -> RequestLog {
        self.world.request_log.clone()
    }

    /// The member list requests of every op 14 received so far, oldest first: guild, channel
    /// and the `member_list_channels` ranges as received (an empty list unsubscribes).
    #[must_use]
    pub fn member_list_requests(&self) -> Vec<(Snowflake, Snowflake, Vec<MemberListRange>)> {
        self.world.member_list_requests.all()
    }

    /// A step of the security tests (multi-instance plan, Task 31; spec §11): while `to` is
    /// set, every API request (`/api/v1/…`) is answered with a `307` to the same path and
    /// query on `to` (another world's origin), before it is handled. `None` ends it.
    pub fn redirect_api_to(&self, to: Option<Url>) {
        self.world.elsewhere.set_redirect(to);
    }

    /// A step of the security tests (multi-instance plan, Task 31; spec §11): while `at` is
    /// set, `POST /channels/{id}/attachments` hands out upload URLs on `at` (another world's
    /// origin) instead of this server's. That world does not know them: the `PUT` is
    /// refused there. `None` ends it.
    pub fn upload_urls_on(&self, at: Option<Url>) {
        self.world.elsewhere.set_uploads(at);
    }
}

impl DevServer {
    /// The voice script of the scenario: plays its `[[voice.step]]`s (or any other step) on
    /// request and tells subscribers what was played.
    #[must_use]
    pub fn voice_script(&self) -> VoiceScript {
        VoiceScript {
            world: Arc::clone(&self.world),
        }
    }
}

/// Plays scripted voice steps on a running [`DevServer`]: what other members do in voice.
/// Their dispatches reach every gateway session; [`VoiceScript::subscribe`] also sees the
/// steps that have no dispatch (speaking).
#[derive(Clone, Debug)]
pub struct VoiceScript {
    world: Arc<World>,
}

impl VoiceScript {
    /// Plays the scenario's step called `name`.
    pub fn trigger(&self, name: &str) -> Result<(), VoiceScriptError> {
        let step = self
            .world
            .voice
            .named(name)
            .ok_or_else(|| VoiceScriptError::UnknownStep(name.to_owned()))?;
        self.run(&step)
    }

    /// Plays `step`, which need not be in the scenario.
    pub fn run(&self, step: &VoiceStep) -> Result<(), VoiceScriptError> {
        self.world.voice.run(step)
    }

    /// The names of the scenario's steps, in file order.
    #[must_use]
    pub fn names(&self) -> Vec<String> {
        self.world.voice.step_names()
    }

    /// The devices of the client's machine the scenario declares (`[[voice.video_device]]`,
    /// `[[voice.audio_input]]`): what the client gives its fake cameras and virtual sound
    /// devices when it runs the scenario with its own fakes. Empty for most scenarios.
    #[must_use]
    pub fn local_devices(&self) -> LocalDevices {
        self.world.voice.local_devices()
    }

    /// Every screen share going on now (a connection with `self_stream`), the signed-in
    /// user's included. After any step this is the truth the fake room follows: one
    /// `screen_share` test-pattern track per remote stream.
    #[must_use]
    pub fn streams(&self) -> Vec<LiveStream> {
        self.world.voice.streams()
    }

    /// Every camera that is on now (a connection with `self_video`), the signed-in user's
    /// included. After any step this is the truth the fake room follows: one `camera`
    /// test-pattern track per remote camera.
    #[must_use]
    pub fn cameras(&self) -> Vec<LiveCamera> {
        self.world.voice.cameras()
    }

    /// Answers the joins that follow with a real media server instead of the fake endpoint
    /// of the scenario: `VOICE_SERVER_UPDATE` names `endpoint` and `token` (which the caller
    /// minted for the room and identity it wants), and goes out before the connection's
    /// `VOICE_STATE_UPDATE`, in the real server's order. For end-to-end tests against a local
    /// `livekit-server`.
    pub fn set_media_server(&self, endpoint: &str, token: &str) {
        self.world
            .voice
            .set_media_server(endpoint.to_owned(), token.to_owned());
    }

    /// Every step played from now on (timed, triggered or run), with the connection and
    /// channel it was resolved to. The fake voice room of `--devserver voice` follows this to
    /// make members speak.
    #[must_use]
    pub fn subscribe(&self) -> tokio::sync::broadcast::Receiver<VoiceStep> {
        self.world.voice.subscribe()
    }
}

impl DevServer {
    /// The chat script of the scenario: plays its `[[textchat.step]]`s (or any other step) on
    /// request.
    #[must_use]
    pub fn chat_script(&self) -> ChatScript {
        ChatScript {
            world: Arc::clone(&self.world),
        }
    }
}

/// Plays scripted chat steps on a running [`DevServer`]: what other members do in a chat
/// (reactions, messages). Their dispatches reach every gateway session.
#[derive(Clone, Debug)]
pub struct ChatScript {
    world: Arc<World>,
}

impl ChatScript {
    /// Plays the scenario's step called `name`.
    pub fn trigger(&self, name: &str) -> Result<(), ChatScriptError> {
        let step = self
            .world
            .chat_step(name)
            .ok_or_else(|| ChatScriptError::UnknownStep(name.to_owned()))?;
        self.run(&step)
    }

    /// Plays `step`, which need not be in the scenario.
    pub fn run(&self, step: &ChatStep) -> Result<(), ChatScriptError> {
        self.world.run_chat_step(step)
    }

    /// The names of the scenario's chat steps, in file order.
    #[must_use]
    pub fn names(&self) -> Vec<String> {
        self.world.chat_step_names()
    }

    /// [`DevServer::passive_tick`], for a client that reaches the devserver only through its
    /// chat script (the app's runtime with `--devserver`).
    pub fn passive_tick(&self) {
        self.world.passive_tick();
    }
}

impl DevServer {
    /// What other people's clients see of the signed-in user: the op 3s the server received
    /// and the `PRESENCE_UPDATE`s a watcher (a friend) gets.
    #[must_use]
    pub fn presence(&self) -> PresenceWatch {
        PresenceWatch {
            world: Arc::clone(&self.world),
        }
    }

    /// Plays one passive-sync tick now, as the scenario's clock does every
    /// `passive_interval_ms`: a member of each large guild posts, then every session for which
    /// the guild is not active gets a `PASSIVE_UPDATES` with the channels that changed.
    pub fn passive_tick(&self) {
        self.world.passive_tick();
    }
}

impl DevServer {
    /// The gateway's connections and the members' statuses: what a test of reconnecting
    /// drives (#706).
    #[must_use]
    pub fn gateway(&self) -> GatewayControl {
        GatewayControl {
            world: Arc::clone(&self.world),
        }
    }
}

/// Cuts gateway connections and changes members' statuses on a running [`DevServer`] (see
/// [`DevServer::gateway`]).
#[derive(Clone, Debug)]
pub struct GatewayControl {
    world: Arc<World>,
}

impl GatewayControl {
    /// Cuts every gateway connection without a close frame, as a network drop does. With
    /// `resumable` the server keeps the sessions, as the real server does for a while: the
    /// client's `RESUME` gets the dispatches it missed and `RESUMED`, but not the member list
    /// updates of the time it was away (the real server does not replay those). Without, the
    /// sessions end and a `RESUME` is answered with `INVALID_SESSION` (`false`), so the
    /// client identifies afresh.
    pub fn drop_connections(&self, resumable: bool) {
        self.world.connections.drop_all(&self.world, resumable);
    }

    /// How many connections have a live session (after `READY` or `RESUMED`).
    #[must_use]
    pub fn live_connections(&self) -> usize {
        self.world.connections.live()
    }

    /// With `held`, every `IDENTIFY` from now on waits for its `READY` until called again
    /// without: the session is not live meanwhile, as when the server is slow to answer. A
    /// test of clients that must not wait for each other holds one server's gateway.
    pub fn hold_ready(&self, held: bool) {
        self.world.connections.hold_ready(held);
    }

    /// How many `IDENTIFY`s were answered with `READY` so far.
    #[must_use]
    pub fn identifies(&self) -> usize {
        self.world.connections.identifies()
    }

    /// How many `IDENTIFY`s were received so far, those whose `READY` is held
    /// ([`hold_ready`](Self::hold_ready)) included.
    #[must_use]
    pub fn identifies_received(&self) -> usize {
        self.world.connections.identifies_received()
    }

    /// How many `RESUME`s were answered with `RESUMED` so far.
    #[must_use]
    pub fn resumes(&self) -> usize {
        self.world.connections.resumes()
    }

    /// `user`, a member of the fixtures, is now `status`, as their own client would say:
    /// every connected session subscribed to a member list of their guild is sent the
    /// updated list, and every later session starts from it.
    pub fn set_member_status(&self, user: Snowflake, status: UserStatus) {
        self.world.member_statuses.set(user, status);
    }
}

impl DevServer {
    /// Every report filed so far (`POST /reports/flows/message/submissions` and the legacy
    /// `POST /reports/message`), in order, each body as the client sent it.
    #[must_use]
    pub fn reports(&self) -> Vec<serde_json::Value> {
        self.world.reports()
    }
}

impl DevServer {
    /// The administration side of the scenario: its scripted steps (another administrator's
    /// client reordering roles and channels), the guild state as administration changed it,
    /// and the knobs a test turns (the role limit, the reorder lock).
    #[must_use]
    pub fn admin_script(&self) -> AdminScript {
        AdminScript {
            world: Arc::clone(&self.world),
        }
    }
}

/// Plays scripted administration steps on a running [`DevServer`] and shows what
/// administration changed (see [`DevServer::admin_script`]).
#[derive(Clone, Debug)]
pub struct AdminScript {
    world: Arc<World>,
}

impl AdminScript {
    /// Plays the scenario's step called `name` (`[[serveradmin.step]]`).
    pub fn trigger(&self, name: &str) -> Result<(), AdminScriptError> {
        let step = self
            .world
            .admin_step(name)
            .ok_or_else(|| AdminScriptError::UnknownStep(name.to_owned()))?;
        self.run(&step)
    }

    /// Plays `step`, which need not be in the scenario.
    pub fn run(&self, step: &AdminStep) -> Result<(), AdminScriptError> {
        self.world.run_admin_step(step)
    }

    /// The names of the scenario's administration steps, in file order.
    #[must_use]
    pub fn names(&self) -> Vec<String> {
        self.world.admin_step_names()
    }

    /// `user`'s member of `guild` as it is now (`READY`-shaped: `user` is `{id}`); `None`
    /// for someone who is not a member of a guild of `READY`.
    #[must_use]
    pub fn member(&self, guild: Snowflake, user: Snowflake) -> Option<serde_json::Value> {
        self.world.admin_member(guild, user)
    }

    /// Every role of `guild` as it is now (`GuildRoleResponse`s).
    #[must_use]
    pub fn roles(&self, guild: Snowflake) -> Vec<serde_json::Value> {
        self.world.admin_roles(guild)
    }

    /// `POST /guilds/{id}/roles` is refused with `MAX_GUILD_ROLES` once a guild has `limit`
    /// roles (the scenario's `max_roles`; 250 by default, as the server).
    pub fn set_max_roles(&self, limit: usize) {
        self.world.set_max_roles(limit);
    }

    /// The next `PATCH /guilds/{id}/roles` is refused once, as when another reorder holds the
    /// server's lock (423 `GENERAL_ERROR`, `Retry-After: 2`).
    pub fn lock_next_reorder(&self) {
        self.world.lock_next_reorder();
    }

    /// Every administration request the server accepted so far, oldest first, with its body
    /// as sent (the identity check's fields included) and the sudo token it carried.
    #[must_use]
    pub fn recorded(&self) -> Vec<RecordedRequest> {
        self.world.recorded_admin()
    }

    /// The next `POST /guilds/{id}/members-search` answers `indexing: true` with no members
    /// (as `[serveradmin] indexing_first = true` does for the first one).
    pub fn index_members_first(&self) {
        self.world.index_members_first();
    }

    /// Whether the account has an authenticator from now on: the identity check then asks
    /// for the scenario's TOTP code instead of the password (`[serveradmin]
    /// account_has_2fa`).
    pub fn set_account_has_2fa(&self, has_2fa: bool) {
        self.world.set_account_has_2fa(has_2fa);
    }
}

impl DevServer {
    /// The profile side of the scenario: its `[[profile.remote]]` steps (the account's other
    /// session saving the profile, another member changing their name and avatar), fired by
    /// name.
    #[must_use]
    pub fn profile_script(&self) -> ProfileScript {
        ProfileScript {
            world: Arc::clone(&self.world),
        }
    }
}

/// Plays the scenario's profile steps on a running [`DevServer`] (see
/// [`DevServer::profile_script`]). Their `USER_UPDATE` and `GUILD_MEMBER_UPDATE` reach every
/// gateway session.
#[derive(Clone, Debug)]
pub struct ProfileScript {
    world: Arc<World>,
}

impl ProfileScript {
    /// Plays the scenario's step called `name` (`[[profile.remote]]`).
    pub fn trigger(&self, name: &str) -> Result<(), ProfileScriptError> {
        self.world.run_profile_step(name)
    }

    /// The names of the scenario's profile steps, in file order.
    #[must_use]
    pub fn names(&self) -> Vec<String> {
        self.world.profile_step_names()
    }
}

/// The signed-in user's presence as a friend's session sees it (see [`DevServer::presence`]).
#[derive(Clone, Debug)]
pub struct PresenceWatch {
    world: Arc<World>,
}

impl PresenceWatch {
    /// The `d` of every op 3 the server received, in order.
    #[must_use]
    pub fn ops(&self) -> Vec<serde_json::Value> {
        self.world.presence.ops()
    }

    /// The `presence` of every `IDENTIFY` that carried one, in order (not in
    /// [`ops`](Self::ops)).
    #[must_use]
    pub fn identified(&self) -> Vec<serde_json::Value> {
        self.world.presence.identified()
    }

    /// How many op 3s the server dropped past its rate limit (5 per 20 s per connection,
    /// with game activity on): they are not in [`ops`](Self::ops).
    #[must_use]
    pub fn op3_dropped(&self) -> usize {
        self.world.presence.dropped()
    }

    /// How many more op 3s the rate limit would take now: 5 less those taken in the last
    /// 20 s, counted on every connection (at most what one connection may still send).
    #[must_use]
    pub fn op3_room(&self) -> usize {
        self.world.presence.op3_room()
    }

    /// Every `PRESENCE_UPDATE` payload a watcher got, in order: one per change of the
    /// presence, never the same twice in a row.
    #[must_use]
    pub fn published(&self) -> Vec<serde_json::Value> {
        self.world.presence.published()
    }

    /// The `PRESENCE_UPDATE` payloads published from now on.
    #[must_use]
    pub fn subscribe(&self) -> tokio::sync::broadcast::Receiver<serde_json::Value> {
        self.world.presence.subscribe()
    }

    /// Plays the scenario's activity step called `name` (`[[activity.step]]`): another
    /// session of the user, which only a watcher sees.
    pub fn trigger(&self, name: &str) -> Result<(), ActivityScriptError> {
        let step = self
            .world
            .presence
            .step(name)
            .ok_or_else(|| ActivityScriptError::UnknownStep(name.to_owned()))?;
        self.run(&step)
    }

    /// Plays `step`, which need not be in the scenario.
    pub fn run(&self, step: &ActivityStep) -> Result<(), ActivityScriptError> {
        self.world.presence.run(step);
        Ok(())
    }

    /// The names of the scenario's activity steps, in file order.
    #[must_use]
    pub fn step_names(&self) -> Vec<String> {
        self.world.presence.step_names()
    }

    /// Pins the scenario clock, in Unix milliseconds, against which the `started_at` of an
    /// activity is checked (more than a day ahead or 365 days old is refused, up to a day
    /// ahead is clamped to it); `None` is the system clock (the default).
    pub fn set_clock_ms(&self, clock_ms: Option<u64>) {
        self.world.presence.set_clock_ms(clock_ms);
    }
}

impl DevServer {
    /// The settings side of the scenario (Settings plan, Task 6): its `[[settings.step]]`s
    /// (another device's settings write, an export moving on, a refusal of the next settings
    /// write), fired by name, and the scenario's clock, which the TOTP check, the
    /// voice-activity cooldown and every date of these routes read.
    #[must_use]
    pub fn settings_script(&self) -> SettingsScript {
        SettingsScript {
            world: Arc::clone(&self.world),
        }
    }
}

/// Plays the scenario's settings steps and moves its clock on a running [`DevServer`] (see
/// [`DevServer::settings_script`]).
#[derive(Clone, Debug)]
pub struct SettingsScript {
    world: Arc<World>,
}

impl SettingsScript {
    /// Plays the scenario's step called `name` (`[[settings.step]]`).
    pub fn trigger(&self, name: &str) -> Result<(), SettingsScriptError> {
        self.world.run_settings_step(name)
    }

    /// The names of the scenario's settings steps, in file order.
    #[must_use]
    pub fn names(&self) -> Vec<String> {
        self.world.settings_step_names()
    }

    /// The scenario's time, in Unix milliseconds (`[settings] now` when the server started).
    #[must_use]
    pub fn clock_ms(&self) -> u64 {
        self.world.clock_ms()
    }

    /// Sets the scenario's time, in Unix milliseconds.
    pub fn set_clock_ms(&self, clock_ms: u64) {
        self.world.set_clock_ms(clock_ms);
    }

    /// Moves the scenario's time on.
    pub fn advance_clock(&self, by: std::time::Duration) {
        self.world.advance_clock(by);
    }
}

impl DevServer {
    /// The game icons side of the scenario (game icons client plan Task 4): the server's own
    /// clock, which the race icon (app 1000003, missing for 2 s after its first request)
    /// reads. Taking the script stops that clock following real time: from then on only
    /// [`GameIconsScript::advance_clock`] moves it.
    #[must_use]
    pub fn game_icons_script(&self) -> GameIconsScript {
        self.world.game_icons.freeze_clock();
        GameIconsScript {
            world: Arc::clone(&self.world),
        }
    }
}

/// Moves the game icons' clock of a running [`DevServer`] (see
/// [`DevServer::game_icons_script`]).
#[derive(Clone, Debug)]
pub struct GameIconsScript {
    world: Arc<World>,
}

impl GameIconsScript {
    /// Moves the clock the race icon reads on by `by`.
    pub fn advance_clock(&self, by: std::time::Duration) {
        self.world.game_icons.advance_clock(by);
    }
}

impl DevServer {
    /// The member cosmetics side of the scenario (member cosmetics plan, Task 18): its
    /// `[[cosmetics.step]]`s (another member changing a community's banners), fired by name.
    #[must_use]
    pub fn cosmetics_script(&self) -> CosmeticsScript {
        CosmeticsScript {
            world: Arc::clone(&self.world),
        }
    }
}

/// Plays the scenario's cosmetics steps on a running [`DevServer`] (see
/// [`DevServer::cosmetics_script`]). Their `GUILD_NAMEPLATES_UPDATE` (and the
/// `GUILD_MEMBER_UPDATE`s of a banner taken off its wearers) reach every gateway session.
#[derive(Clone, Debug)]
pub struct CosmeticsScript {
    world: Arc<World>,
}

impl CosmeticsScript {
    /// Plays the scenario's step called `name` (`[[cosmetics.step]]`).
    pub fn trigger(&self, name: &str) -> Result<(), CosmeticsScriptError> {
        self.world.run_cosmetics_step(name)
    }

    /// The names of the scenario's cosmetics steps, in file order.
    #[must_use]
    pub fn names(&self) -> Vec<String> {
        self.world.cosmetics_step_names()
    }
}

impl Drop for DevServer {
    fn drop(&mut self) {
        self.task.abort();
    }
}
