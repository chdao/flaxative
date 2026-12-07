//! Unread counts acceptance (unread counts plan, Task 15; spec §2, §7 to §9): the whole
//! client, in-process, against the devserver's scenarios `unread_counts`,
//! `unread_counts_upstream`, `unread_counts_passive`, `unread_counts_flaky` and the two worlds
//! of `unread_counts_accounts`. Tokens live in a `MemoryTokenStore`, files under
//! `Paths::under(tempdir)`; the voice room and sound devices are the fakes. No window, keyring
//! or desktop; nothing here names the live instance. What the rail would draw is read from
//! `flaxative_ui::screens::main::rail_model` (nothing is drawn); the user's clicks are the
//! `UserAction`s the views send (selecting a community and a channel, the message list
//! reporting its bottom, "Mark as unread", the guild menu's "Mark as read").
//!
//! The communities of `unread_counts` (`fixtures/scenarios/unread_counts.toml`): "All Read"
//! (0), "Three New" (3), "Forty Two" (42), "Firehose" (150, counted 100: "99+"), "Pings" (7,
//! 2 of them mentions), "Hushed" (muted, 5 and a mention), "Fresh" (never read, 4: only the
//! route counts it), "Back Room" (#front-desk 2, and #staff-only, which the server refuses to
//! count). Its timeline: 4 s after READY ada posts in #three-new, 5 s the newest message of
//! #forty-two is deleted, 6 s another device reads #pings to the end.
//!
//! "Forked" (from daily use) has an unread forum and media channel, whose newest "messages"
//! are posts the server does not count in the channel: the planner asks for them at most
//! `UNUSABLE_ANSWERS` times and the community keeps its plain pill (found by this test; see
//! `an_answer_short_of_the_newest_message_is_not_asked_for_ever` in `flaxative-core`).
//!
//! Waits are on conditions with a 10 s limit, except where the planner's own waits are longer
//! (the flaky route's retries, 5 s and then 30 s, are real time: the runtime's timers are
//! tokio's and the runtime is not paused).

#![cfg(feature = "devserver")]

use std::collections::BTreeMap;
use std::io::{self, Write};
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex, OnceLock};
use std::time::Duration;

use flaxative::{ClientSnapshot, Config, Handle, Runtime, VoiceBackend};
use flaxative_audio::NullHost;
use flaxative_core::notif_settings::Clock;
use flaxative_core::{AccountKey, App, Auth, ClientAction, ClientEvent, CoreEvent, UserAction};
use flaxative_platform::{MemoryTokenStore, Paths, TokenStore};
use flaxative_ui::screens::main::{GuildRailItem, rail_model};
use flaxative_voice::FakeRoom;
use fluxer_devserver::{DEMO_LOGIN, DEMO_PASSWORD, DevServer, DevWorlds};
use fluxer_proto::{Snowflake, Timestamp};
use secrecy::SecretString;
use tokio::sync::mpsc;
use url::Url;

/// The communities of `fixtures/unread_counts/*.json` and daily use's two.
const FORKED: Snowflake = Snowflake(1_554_245_914_976_059_392);
const BIG: Snowflake = Snowflake(1_554_245_914_976_059_400);
const ALL_READ: Snowflake = Snowflake(1_554_245_914_976_059_500);
const THREE_NEW: Snowflake = Snowflake(1_554_245_914_976_059_501);
const FORTY_TWO: Snowflake = Snowflake(1_554_245_914_976_059_502);
const FIREHOSE: Snowflake = Snowflake(1_554_245_914_976_059_503);
const PINGS: Snowflake = Snowflake(1_554_245_914_976_059_504);
const HUSHED: Snowflake = Snowflake(1_554_245_914_976_059_505);
const FRESH: Snowflake = Snowflake(1_554_245_914_976_059_506);
const BACK_ROOM: Snowflake = Snowflake(1_554_245_914_976_059_507);
/// Their channels.
const FIREHOSE_CHANNEL: Snowflake = Snowflake(1_554_245_923_565_994_503);
const FRONT_DESK: Snowflake = Snowflake(1_554_245_923_565_994_507);
const NEVER_OPENED: Snowflake = Snowflake(1_554_245_923_565_994_506);
const STAFF_ONLY: Snowflake = Snowflake(1_554_245_923_565_994_508);
/// Big's #lobby and #chatter, where the passive clock's members post.
const LOBBY: Snowflake = Snowflake(1_554_245_923_565_994_000);
const CHATTER: Snowflake = Snowflake(1_554_245_923_565_994_001);
/// Forked's forum #ideas and media channel #gallery.
const IDEAS: Snowflake = Snowflake(1_554_245_923_565_993_991);
const GALLERY: Snowflake = Snowflake(1_554_245_923_565_993_992);
const ROUTE: &str = "/api/v1/read-states/unread-counts";
const STEP: Duration = Duration::from_secs(10);

fn fixtures() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).join("../../fixtures")
}

// ---------------------------------------------------------------------------------------
// What the client and the API log (for the_log_names_no_channel_name_or_message)

fn logs() -> &'static Arc<Mutex<Vec<u8>>> {
    static LOGS: OnceLock<Arc<Mutex<Vec<u8>>>> = OnceLock::new();
    LOGS.get_or_init(|| {
        let logs: Arc<Mutex<Vec<u8>>> = Arc::default();
        let writer = {
            let logs = Arc::clone(&logs);
            move || Capture(Arc::clone(&logs))
        };
        let subscriber = tracing_subscriber::fmt()
            .with_env_filter("warn,flaxative=trace,flaxative_core=trace,fluxer_api=trace")
            .with_writer(writer)
            .with_ansi(false)
            .finish();
        tracing::subscriber::set_global_default(subscriber).expect("one subscriber");
        logs
    })
}

struct Capture(Arc<Mutex<Vec<u8>>>);

impl Write for Capture {
    fn write(&mut self, buf: &[u8]) -> io::Result<usize> {
        self.0
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
            .extend_from_slice(buf);
        Ok(buf.len())
    }

    fn flush(&mut self) -> io::Result<()> {
        Ok(())
    }
}

// ---------------------------------------------------------------------------------------
// The rig: one client, its accounts signed in as the window signs them in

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
        && app.guilds.by_id.contains_key(&THREE_NEW)
}

struct Rig {
    /// The UI's queue: the runtime stops when nobody holds it.
    _events: mpsc::Sender<CoreEvent>,
    handle: Handle,
}

impl Rig {
    /// A client whose files are under `home` and whose tokens are `tokens`; its first
    /// account signs in on `first` (its update feed too).
    fn start(home: &Path, tokens: &Arc<MemoryTokenStore>, first: &DevServer) -> Rig {
        let (room, _room) = FakeRoom::new();
        let (host, audio) = NullHost::new();
        let config = Config {
            update_feed_base: Some(first.update_feed().feed_base()),
            audio_null: true,
            ..Config::default()
        };
        let (events, _applied, handle) = Runtime::new(config, Paths::under(home))
            .with_default_instance(first.instance_url.clone())
            .with_token_store(Arc::clone(tokens) as Arc<dyn TokenStore>)
            .with_clock(Clock::Fixed(
                Timestamp::from_unix_millis(1_763_100_000_000).expect("a timestamp"),
            ))
            .with_voice_backend(VoiceBackend::paced_null(room, host, audio))
            .start();
        Rig {
            _events: events,
            handle,
        }
    }

    async fn send(&self, event: ClientEvent) {
        self.handle
            .client_events()
            .send(event)
            .await
            .expect("the runtime is running");
    }

    async fn act(&self, key: AccountKey, action: UserAction) {
        self.send(ClientEvent::Account(key, CoreEvent::User(action)))
            .await;
    }

    fn client(&self) -> Arc<ClientSnapshot> {
        Arc::clone(&self.handle.client_snapshots().borrow())
    }

    async fn wait_within(
        &self,
        limit: Duration,
        what: &str,
        condition: impl Fn(&ClientSnapshot) -> bool,
    ) -> Arc<ClientSnapshot> {
        let mut snapshots = self.handle.client_snapshots();
        let waited =
            tokio::time::timeout(limit, snapshots.wait_for(|client| condition(client))).await;
        match waited {
            Ok(Ok(snapshot)) => Arc::clone(&snapshot),
            Ok(Err(_)) => panic!("the runtime stopped while waiting for: {what}"),
            Err(_) => panic!(
                "timed out waiting for: {what}\nthe rail:\n{}",
                describe(&self.client())
            ),
        }
    }

    async fn wait_for(
        &self,
        what: &str,
        condition: impl Fn(&ClientSnapshot) -> bool,
    ) -> Arc<ClientSnapshot> {
        self.wait_within(STEP, what, condition).await
    }

    /// Waits until the rail of `key` satisfies `condition`.
    async fn wait_rail(
        &self,
        key: AccountKey,
        what: &str,
        condition: impl Fn(&Rail) -> bool,
    ) -> Rail {
        let client = self
            .wait_for(what, |client| condition(&Rail::of(client, key)))
            .await;
        Rail::of(&client, key)
    }

    /// Signs in as `login` on `instance`: at the login screen for the `first` account,
    /// through "Add an account" for the others. Waits for its live `READY`; returns its key.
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

    /// Opens `channel` of `guild` with the window focused and the message list at its
    /// bottom, as the shell reports it: the channel is being read.
    async fn read(&self, key: AccountKey, guild: Snowflake, channel: Snowflake) {
        self.act(key, UserAction::WindowFocus(true)).await;
        self.act(key, UserAction::SelectGuild(Some(guild))).await;
        self.act(key, UserAction::SelectChannel(channel)).await;
        self.wait_for("the channel's messages", |client| {
            app_of(client, key).is_some_and(|app| {
                app.messages
                    .by_channel
                    .get(&channel)
                    .is_some_and(|messages| messages.is_loaded())
            })
        })
        .await;
        self.act(
            key,
            UserAction::ViewportAtBottom {
                channel_id: channel,
                at_bottom: true,
            },
        )
        .await;
    }
}

/// One account's rail, by community, as the window would draw it.
#[derive(Clone, Debug)]
struct Rail(BTreeMap<Snowflake, GuildRailItem>);

impl Rail {
    fn of(client: &ClientSnapshot, key: AccountKey) -> Rail {
        let rail = rail_model(client);
        let group = rail.groups.into_iter().find(|group| group.key == key);
        Rail(
            group
                .map(|group| {
                    group
                        .guilds
                        .into_iter()
                        .map(|guild| (guild.id, guild))
                        .collect()
                })
                .unwrap_or_default(),
        )
    }

    fn get(&self, guild: Snowflake) -> &GuildRailItem {
        self.0.get(&guild).expect("the community is in the rail")
    }

    /// The number of `guild` (`None`: the plain pill, or nothing).
    fn count(&self, guild: Snowflake) -> Option<u32> {
        self.0.get(&guild).and_then(|guild| guild.unread_count)
    }

    fn unread(&self, guild: Snowflake) -> bool {
        self.0.get(&guild).is_some_and(|guild| guild.unread)
    }

    /// Every community's number.
    fn counts(&self) -> BTreeMap<Snowflake, Option<u32>> {
        self.0
            .iter()
            .map(|(id, guild)| (*id, guild.unread_count))
            .collect()
    }
}

fn describe(client: &ClientSnapshot) -> String {
    let rail = rail_model(client);
    let mut out = String::new();
    for group in &rail.groups {
        for guild in &group.guilds {
            out.push_str(&format!(
                "  {} unread={} mentions={} count={:?}\n",
                guild.name, guild.unread, guild.mentions, guild.unread_count
            ));
        }
    }
    out
}

/// The bodies of the route's calls (the channels asked for), oldest first.
fn route_calls(server: &DevServer) -> Vec<Vec<Snowflake>> {
    server
        .request_log()
        .entries()
        .into_iter()
        .filter(|seen| seen.path == ROUTE)
        .map(|seen| {
            seen.body
                .and_then(|body| body.get("channel_ids").cloned())
                .and_then(|ids| serde_json::from_value::<Vec<Snowflake>>(ids).ok())
                .unwrap_or_default()
        })
        .collect()
}

/// What the scenario's rail shows once READY and the route's first answer are in, before the
/// timeline's first step (4 s).
fn at_start(rail: &Rail) -> bool {
    rail.count(THREE_NEW) == Some(3)
        && rail.count(FORTY_TWO) == Some(42)
        && rail.count(FIREHOSE) == Some(100)
        && rail.count(PINGS) == Some(7)
        && rail.count(FRESH) == Some(4)
}

/// What it shows once the timeline played: a message in #three-new, a delete in
/// #forty-two, #pings read on another device.
fn after_timeline(rail: &Rail) -> bool {
    rail.count(THREE_NEW) == Some(4)
        && rail.count(FORTY_TWO) == Some(41)
        && !rail.unread(PINGS)
        && rail.count(FRESH) == Some(4)
}

async fn signed_in(scenario: &str) -> (DevServer, tempfile::TempDir, Rig, AccountKey) {
    let server = DevServer::spawn(&fixtures(), scenario);
    let home = tempfile::tempdir().expect("temp dir");
    let tokens = Arc::new(MemoryTokenStore::new());
    let rig = Rig::start(home.path(), &tokens, &server);
    let key = rig.sign_in(&server.instance_url, DEMO_LOGIN, true).await;
    (server, home, rig, key)
}

// ---------------------------------------------------------------------------------------
// The tests

/// Spec §2 items 1, 6, 7, 8, 10, 11 (on start): READY's counts and the route's.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn the_numbers_are_there_after_start() {
    let (server, _home, rig, key) = signed_in("unread_counts").await;
    let rail = rig
        .wait_rail(key, "the numbers after start", at_start)
        .await;
    assert!(rig.client().accounts[0].1.unread_counts_supported());
    // Nothing unread: no number, no pill.
    assert!(!rail.unread(ALL_READ));
    assert_eq!(rail.count(ALL_READ), None);
    // 150 unread: counted 100, drawn "99+".
    assert_eq!(rail.count(FIREHOSE), Some(100));
    // A mention shows both: the red badge (2) and the number of every unread message (7).
    assert_eq!(rail.get(PINGS).mentions, 2);
    assert_eq!(rail.count(PINGS), Some(7));
    // Muted: no number, no pill; its mention keeps the red badge.
    assert!(!rail.unread(HUSHED));
    assert_eq!(rail.count(HUSHED), None);
    assert_eq!(rail.get(HUSHED).mentions, 1);
    // Never read: only the route could count it.
    assert_eq!(rail.count(FRESH), Some(4));
    // One channel the server will not count for this user: the plain pill, never a partial
    // sum (#front-desk's 2 alone).
    assert!(rail.unread(BACK_ROOM));
    assert_eq!(rail.count(BACK_ROOM), None);
    // Forked's forum and media channel cannot be counted: the plain pill. Big is read.
    assert!(rail.unread(FORKED));
    assert_eq!(rail.count(FORKED), None);
    assert!(!rail.unread(BIG));

    // The first request asked for what READY left out, and never for what it counted.
    let calls = route_calls(&server);
    let first = calls.first().expect("the route was asked");
    assert!(first.contains(&STAFF_ONLY) && first.contains(&IDEAS) && first.contains(&GALLERY));
    for counted in [FIREHOSE_CHANNEL, FRONT_DESK] {
        assert!(!first.contains(&counted), "{first:?}");
    }
    // Review Focus 4: the planner does not keep asking. Over the next 12 s (the timeline
    // included) only the forum and media channel are asked again, and at most twice more
    // (three unusable answers for their marker), and #staff-only, left out, never again.
    tokio::time::sleep(Duration::from_secs(12)).await;
    let calls = route_calls(&server);
    assert!(calls.len() <= 3, "{calls:?}");
    for later in &calls[1..] {
        assert!(
            later
                .iter()
                .all(|channel| [IDEAS, GALLERY].contains(channel)),
            "{calls:?}"
        );
    }
}

/// Spec §2 items 2, 3 and 5: the scenario's timeline.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_live_message_a_delete_and_a_remote_ack_move_the_number() {
    let (server, _home, rig, key) = signed_in("unread_counts").await;
    rig.wait_rail(key, "the numbers after start", at_start)
        .await;
    let asked = route_calls(&server).len();
    let rail = rig
        .wait_rail(
            key,
            "4 in Three New, 41 in Forty Two, Pings read",
            after_timeline,
        )
        .await;
    assert_eq!(rail.count(PINGS), None);
    assert_eq!(rail.get(PINGS).mentions, 0);
    // All three followed from the gateway events alone: no request for those channels.
    for call in &route_calls(&server)[asked..] {
        assert!(
            call.iter()
                .all(|channel| [IDEAS, GALLERY].contains(channel)),
            "{call:?}"
        );
    }
}

/// Spec §2 item 4: reading one channel leaves the other's number; reading both removes it.
/// "Back Room" holds #staff-only (refused by the server: the plain pill) and #front-desk (2).
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn reading_a_channel_takes_its_messages_off() {
    let (_server, _home, rig, key) = signed_in("unread_counts").await;
    rig.wait_rail(key, "the numbers after start", at_start)
        .await;
    rig.read(key, BACK_ROOM, STAFF_ONLY).await;
    let rail = rig
        .wait_rail(key, "Back Room shows #front-desk's 2", |rail| {
            rail.count(BACK_ROOM) == Some(2)
        })
        .await;
    // Selected: the window draws its tall bar, not the number (D7).
    assert!(rail.get(BACK_ROOM).selected);
    rig.read(key, BACK_ROOM, FRONT_DESK).await;
    let rail = rig
        .wait_rail(key, "Back Room read", |rail| !rail.unread(BACK_ROOM))
        .await;
    assert_eq!(rail.count(BACK_ROOM), None);
}

/// Spec §2 item 9: "Mark as unread" on a message brings the number back with the messages
/// from that one on (after its acknowledgement, so the server counts from the new marker).
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn mark_unread_brings_the_number_back() {
    let (_server, _home, rig, key) = signed_in("unread_counts").await;
    rig.wait_rail(key, "the numbers after start", at_start)
        .await;
    rig.read(key, FIREHOSE, FIREHOSE_CHANNEL).await;
    rig.wait_rail(key, "Firehose read", |rail| !rail.unread(FIREHOSE))
        .await;
    // Leave it, then mark its fifth newest message unread.
    rig.act(key, UserAction::SelectGuild(Some(ALL_READ))).await;
    let app = rig.client().accounts[0].1.clone();
    let fifth = *app
        .messages
        .by_channel
        .get(&FIREHOSE_CHANNEL)
        .expect("Firehose's messages")
        .items
        .keys()
        .rev()
        .nth(4)
        .expect("five messages");
    rig.act(
        key,
        UserAction::MarkUnread {
            channel_id: FIREHOSE_CHANNEL,
            message_id: fifth,
        },
    )
    .await;
    rig.wait_rail(key, "Firehose shows 5", |rail| {
        rail.count(FIREHOSE) == Some(5)
    })
    .await;
}

/// Spec §2 item 9: the community menu's "Mark as read" removes the number.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn mark_community_read_removes_it() {
    let (_server, _home, rig, key) = signed_in("unread_counts").await;
    rig.wait_rail(key, "the numbers after start", at_start)
        .await;
    for guild in [FORTY_TWO, FIREHOSE] {
        rig.act(key, UserAction::MarkGuildRead(guild)).await;
    }
    let rail = rig
        .wait_rail(key, "Forty Two and Firehose read", |rail| {
            !rail.unread(FORTY_TWO) && !rail.unread(FIREHOSE)
        })
        .await;
    assert_eq!(rail.count(FORTY_TWO), None);
    assert_eq!(rail.count(FIREHOSE), None);
    // The others keep theirs.
    assert_eq!(rail.count(FRESH), Some(4));
}

/// Spec §2 item 12: a restart (the same files and tokens, the same server) shows the same
/// numbers, from READY and the route again.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_restart_shows_the_same_numbers() {
    let server = DevServer::spawn(&fixtures(), "unread_counts");
    let home = tempfile::tempdir().expect("temp dir");
    let tokens = Arc::new(MemoryTokenStore::new());
    let rig = Rig::start(home.path(), &tokens, &server);
    let key = rig.sign_in(&server.instance_url, DEMO_LOGIN, true).await;
    let before = rig
        .wait_rail(key, "the timeline's numbers", after_timeline)
        .await
        .counts();
    rig.handle.shutdown().await;

    let rig = Rig::start(home.path(), &tokens, &server);
    let client = rig
        .wait_for("the account back, live", |client| {
            client
                .accounts
                .iter()
                .any(|(listed, app)| *listed == key && live(app))
        })
        .await;
    assert_eq!(client.accounts.len(), 1);
    // Before the timeline replays on the new connection (4 s): the stored state's numbers.
    let after = rig
        .wait_rail(key, "the same numbers", |rail| rail.counts() == before)
        .await;
    assert_eq!(after.count(THREE_NEW), Some(4));
    assert_eq!(after.count(FORTY_TWO), Some(41));
}

/// The route fills what READY left out (spec §7.4 step 4): the first two calls fail, the
/// retries come 5 s and 30 s later, and the third answers. Until then, plain pills.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn the_route_fills_what_ready_left_out() {
    let (server, _home, rig, key) = signed_in("unread_counts_flaky").await;
    let rail = Rail::of(&rig.client(), key);
    for guild in [THREE_NEW, FORTY_TWO, FIREHOSE, PINGS, FRESH] {
        assert!(rail.unread(guild), "{guild:?}");
        assert_eq!(rail.count(guild), None, "{guild:?}");
    }
    // The retries' waits are real time: 0 s, 5 s, 35 s.
    let rail = rig
        .wait_within(
            Duration::from_secs(60),
            "the numbers after the retries",
            |client| {
                let rail = Rail::of(client, key);
                rail.count(FIREHOSE) == Some(100) && rail.count(FRESH) == Some(4)
            },
        )
        .await;
    let rail = Rail::of(&rail, key);
    assert_eq!(rail.count(THREE_NEW), Some(4));
    assert_eq!(rail.count(FORTY_TWO), Some(41));
    assert!(!rail.unread(PINGS));
    let calls = route_calls(&server);
    assert!(calls.len() >= 3, "{calls:?}");
    // The channels READY left out, three times: two failures, then the answer. (The wanted
    // set may change between them: #pings is read on another device at 6 s, Big's passive
    // news may arrive.)
    for call in &calls[..3] {
        for channel in [FIREHOSE_CHANNEL, NEVER_OPENED, FRONT_DESK] {
            assert!(call.contains(&channel), "{calls:?}");
        }
    }
    // Then nothing but the bounded asks of the forum and media channel (and Big's, whose
    // passive news the scenario's 30 s clock may bring).
    tokio::time::sleep(Duration::from_secs(6)).await;
    let calls = route_calls(&server);
    assert!(calls.len() <= 6, "{calls:?}");
    for later in &calls[3..] {
        assert!(
            later
                .iter()
                .all(|channel| [IDEAS, GALLERY, LOBBY, CHATTER].contains(channel)),
            "{calls:?}"
        );
    }
}

/// Finding 6: in a community the client only hears of through `PASSIVE_UPDATES` (Big, 300
/// members, never opened) the client cannot count on its own; it asks the route again, at
/// most every 30 s per channel (`PASSIVE_REFRESH`). The scenario's passive clock has a member
/// of Big post every 2 s, alternating #lobby and #chatter, and syncs every 2 s.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_passive_community_is_asked_again() {
    let (server, _home, rig, key) = signed_in("unread_counts_passive").await;
    // READY carries no count here: the route answers everything.
    rig.wait_rail(key, "the numbers from the route", |rail| {
        rail.count(FIREHOSE) == Some(100) && rail.count(FRESH) == Some(4)
    })
    .await;
    let first = rig
        .wait_rail(key, "a number on Big", |rail| rail.count(BIG).is_some())
        .await
        .count(BIG)
        .expect("a number");
    let asked = |server: &DevServer, channel: Snowflake| {
        route_calls(server)
            .iter()
            .filter(|call| call.contains(&channel))
            .count()
    };
    assert!(asked(&server, LOBBY) + asked(&server, CHATTER) >= 1);
    // Big keeps changing; after the 30 s refresh it is asked again and its number grows.
    let later = rig
        .wait_within(
            Duration::from_secs(45),
            "a larger number on Big",
            |client| {
                Rail::of(client, key)
                    .count(BIG)
                    .is_some_and(|count| count > first)
            },
        )
        .await;
    assert!(Rail::of(&later, key).count(BIG) > Some(first));
    // Never more often than every 30 s per channel, though Big changes every 2 s: within
    // this test's ~40 s, at most twice each (and once more for a change's ask, at worst).
    assert!(asked(&server, LOBBY) + asked(&server, CHATTER) >= 2);
    for channel in [LOBBY, CHATTER] {
        let times = asked(&server, channel);
        assert!(times <= 3, "{channel:?} asked {times} times");
    }
}

/// Review Focus 4 and Charles's rule: a server without the capability gets no request, and
/// its rail is today's, whatever the user does.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn upstream_server_gets_zero_unread_count_requests() {
    let (server, _home, rig, key) = signed_in("unread_counts_upstream").await;
    assert!(!rig.client().accounts[0].1.unread_counts_supported());
    // The timeline plays: today's pills follow it.
    let rail = rig
        .wait_rail(key, "Pings read by the other device", |rail| {
            !rail.unread(PINGS) && rail.unread(THREE_NEW)
        })
        .await;
    for guild in [THREE_NEW, FORTY_TWO, FIREHOSE, FRESH, BACK_ROOM, FORKED] {
        assert!(rail.unread(guild), "{guild:?}");
    }
    assert!(!rail.unread(ALL_READ) && !rail.unread(HUSHED));
    // The walk: read a channel, mark a message unread, mark a community read, a passive
    // community's news.
    rig.read(key, FIREHOSE, FIREHOSE_CHANNEL).await;
    rig.wait_rail(key, "Firehose read", |rail| !rail.unread(FIREHOSE))
        .await;
    rig.act(key, UserAction::SelectGuild(Some(ALL_READ))).await;
    let app = rig.client().accounts[0].1.clone();
    let fifth = *app.messages.by_channel[&FIREHOSE_CHANNEL]
        .items
        .keys()
        .rev()
        .nth(4)
        .expect("five messages");
    rig.act(
        key,
        UserAction::MarkUnread {
            channel_id: FIREHOSE_CHANNEL,
            message_id: fifth,
        },
    )
    .await;
    rig.wait_rail(key, "Firehose unread again", |rail| rail.unread(FIREHOSE))
        .await;
    rig.act(key, UserAction::MarkGuildRead(FORTY_TWO)).await;
    rig.wait_rail(key, "Forty Two read", |rail| !rail.unread(FORTY_TWO))
        .await;
    // A member of Big posts; the client hears of it only through `PASSIVE_UPDATES`.
    server.passive_tick();
    rig.wait_for("Big's news", |client| Rail::of(client, key).unread(BIG))
        .await;
    tokio::time::sleep(Duration::from_secs(3)).await;

    let client = rig.client();
    let rail = Rail::of(&client, key);
    assert!(
        rail.counts().values().all(Option::is_none),
        "a number on upstream: {:?}",
        rail.counts()
    );
    assert!(route_calls(&server).is_empty());
    assert!(
        server
            .request_log()
            .entries()
            .iter()
            .all(|seen| !seen.path.contains("unread-counts")),
        "a request to the route"
    );
}

/// Every account follows its own server (spec §8.4): numbers on the fork, today's pills on
/// upstream, and no request to upstream.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn two_accounts_one_with_counts() {
    let worlds = DevWorlds::spawn(&fixtures(), "unread_counts_accounts");
    let home = tempfile::tempdir().expect("temp dir");
    let tokens = Arc::new(MemoryTokenStore::new());
    let rig = Rig::start(home.path(), &tokens, &worlds.first);
    let with = rig
        .sign_in(&worlds.first.instance_url, DEMO_LOGIN, true)
        .await;
    let upstream = rig
        .sign_in(&worlds.second.instance_url, DEMO_LOGIN, false)
        .await;
    assert_ne!(with, upstream);
    let client = rig
        .wait_for("numbers in the first group", |client| {
            at_start(&Rail::of(client, with)) || after_timeline(&Rail::of(client, with))
        })
        .await;
    let first = Rail::of(&client, with);
    assert_eq!(first.count(FIREHOSE), Some(100));
    let second = Rail::of(&client, upstream);
    assert!(second.unread(FIREHOSE) && second.unread(FRESH));
    assert!(
        second.counts().values().all(Option::is_none),
        "{:?}",
        second.counts()
    );
    tokio::time::sleep(Duration::from_secs(3)).await;
    assert!(!route_calls(&worlds.first).is_empty());
    assert!(route_calls(&worlds.second).is_empty());
    assert!(
        Rail::of(&rig.client(), upstream)
            .counts()
            .values()
            .all(Option::is_none)
    );
}

/// Spec §9: no message content, author or channel name in a line of this work.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn the_log_names_no_channel_name_or_message() {
    let logs = logs();
    let (_server, _home, rig, key) = signed_in("unread_counts").await;
    rig.wait_rail(key, "the timeline's numbers", after_timeline)
        .await;
    rig.act(key, UserAction::MarkGuildRead(FORTY_TWO)).await;
    rig.wait_rail(key, "Forty Two read", |rail| !rail.unread(FORTY_TWO))
        .await;
    let text = String::from_utf8_lossy(
        &logs
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
            .clone(),
    )
    .into_owned();
    let lines: Vec<&str> = text
        .lines()
        .filter(|line| line.to_lowercase().contains("unread count"))
        .collect();
    assert!(!lines.is_empty(), "the work logs what it does:\n{text}");
    for secret in [
        // Channel and community names.
        "three-new",
        "forty-two",
        "firehose",
        "Pings",
        "staff-only",
        "front-desk",
        "never-opened",
        "Three New",
        "Back Room",
        "Firehose",
        // Messages of #pings and #hushed-chat.
        "Morning all",
        "got a sec",
        "review this one",
        "look at this",
        // Authors.
        "ada",
        "grace",
    ] {
        for line in &lines {
            assert!(!line.contains(secret), "a line names {secret:?}: {line}");
        }
    }
}
