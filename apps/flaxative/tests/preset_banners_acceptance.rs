//! Preset name banners acceptance (preset banners plan, Task 12; spec §2, §7, §8): the whole
//! client, in-process, against the devserver. Tokens live in a `MemoryTokenStore`, files under
//! `Paths::under(tempdir)`; the voice room and sound devices are the fakes. No window, keyring
//! or desktop; nothing here names the live instance. Models are read, nothing is drawn: what a
//! row would draw is `flaxative_ui`'s row model and `member_list::row_preset`, what the picker
//! shows is `preset_picker::section`.
//!
//! The worlds:
//! - `cosmetics_presets`: the fork with flag and preset banners. In "Forked" ada wears `ocean`
//!   (over her own banner), grace `gold`, Linus `carbon`, Bob `starfield`, mallory `zz_future`
//!   (a code no build has a recipe for) over the picture "Dunes"; Zoé a flag; hedy `ember`, with
//!   the feature off for her, so none of hers is sent.
//! - `cosmetics_presets_accounts`: the same with a second login ("dora") and, beside it on
//!   `localhost`, `cosmetics_flags` (the fork before the deploy: flags, no presets).
//! - `cosmetics_flags` alone, for the upstream walk.
//!
//! The window's part is played as `flaxative_ui::app` plays it: "Edit community profile"
//! (`community_profile::{open_on, sync, update}`) and the member menu's rows. Waits are on
//! conditions with a 10 s limit.
//!
//! - `the_rows_carry_their_presets_after_start`.
//! - `pick_save_and_see_it` (and a second account sees it).
//! - `picking_a_preset_takes_the_flag_off`, `picking_a_flag_takes_the_preset_off`.
//! - `everywhere_and_remove`.
//! - `a_moderator_reset_takes_it_off`.
//! - `an_unknown_code_shows_the_picture`.
//! - `a_restart_shows_the_same`.
//! - `upstream_server_gets_no_preset` (Review Focus 1).
//! - `two_accounts_one_with_presets`.
//! - `the_log_names_no_code`: the client's whole log (`trace` for its own crates) never names
//!   a worn code.

#![cfg(feature = "devserver")]

use std::io::{self, Write};
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex, OnceLock, PoisonError};
use std::time::Duration;

use flaxative::{ClientSnapshot, Config, Handle, Runtime, VoiceBackend};
use flaxative_audio::NullHost;
use flaxative_core::menus::{self, MenuItem, MenuItemKind, MenuModel, UserMenuContext};
use flaxative_core::notif_settings::Clock;
use flaxative_core::{AccountKey, App, Auth, ClientAction, ClientEvent, CoreEvent, UserAction};
use flaxative_platform::{MemoryTokenStore, Paths, TokenStore};
use flaxative_ui::Local;
use flaxative_ui::screens::main::cosmetics_picker::{self, Message as Pick};
use flaxative_ui::screens::main::member_list::{self, ListKind};
use flaxative_ui::screens::main::modals::community_profile::{self, Message as Sheet};
use flaxative_ui::screens::main::{self, media, preset_picker};
use flaxative_ui::widgets::preset_banner::{Lookup, PresetCode, catalogue};
use flaxative_voice::FakeRoom;
use fluxer_devserver::{DEMO_LOGIN, DEMO_PASSWORD, DevServer, DevWorlds, RequestLog, SECOND_LOGIN};
use fluxer_proto::models::{FlagCode, Patch, SetCosmetics};
use fluxer_proto::{Snowflake, Timestamp};
use secrecy::SecretString;
use serde_json::Value;
use tokio::sync::mpsc;
use url::Url;

const FORKED: Snowflake = Snowflake(1_554_245_914_976_059_392);
const SECOND: Snowflake = Snowflake(1_554_245_914_976_059_393);
const GENERAL: Snowflake = Snowflake(1_554_245_923_565_993_984);
/// `demo` ("charlie"), the owner of "Forked"; wears nothing at the start.
const ME: Snowflake = Snowflake(1_554_240_000_000_000_001);
/// `ocean`, over her own banner.
const ADA: Snowflake = Snowflake(1_554_240_000_000_000_002);
/// A picture banner, no preset.
const RELAY: Snowflake = Snowflake(1_554_240_000_000_000_003);
/// `gold`; "dora" (`demo2`) signs in with her id.
const GRACE: Snowflake = Snowflake(1_554_240_000_000_000_004);
/// `carbon`, and nothing else.
const LINUS: Snowflake = Snowflake(1_554_240_000_000_000_005);
/// `ember`, with the feature off for her: none of hers is sent.
const HEDY: Snowflake = Snowflake(1_554_240_000_000_000_006);
/// The flag `CA-QC`.
const ZOE: Snowflake = Snowflake(1_554_240_000_000_000_012);
/// `starfield`.
const BOB: Snowflake = Snowflake(1_554_240_000_000_000_015);
/// `zz_future`, over the picture "Dunes".
const MALLORY: Snowflake = Snowflake(1_554_240_000_000_000_016);
const DUNES: Snowflake = Snowflake(1_560_000_000_000_000_102);
/// A well-formed code no build has a recipe for.
const UNKNOWN: &str = "zz_future";
/// The codes these tests see worn or wear, which the log must never name.
const WORN: [&str; 9] = [
    "ocean",
    "gold",
    "carbon",
    "starfield",
    "ember",
    "sunset",
    "borealis",
    "cobalt",
    UNKNOWN,
];
const STEP: Duration = Duration::from_secs(10);

fn fixtures() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).join("../../fixtures")
}

fn code(text: &str) -> PresetCode {
    PresetCode::new(text).expect("a code")
}

fn flag(text: &str) -> FlagCode {
    FlagCode::new(text).expect("a flag")
}

// ---------------------------------------------------------------------------------------
// The log

/// Everything the client logs, from every test of this binary, at `trace` for its own crates
/// (the devserver's own log is left out: it is the server).
fn logs() -> &'static Arc<Mutex<Vec<u8>>> {
    static LOGS: OnceLock<Arc<Mutex<Vec<u8>>>> = OnceLock::new();
    LOGS.get_or_init(|| {
        let logs: Arc<Mutex<Vec<u8>>> = Arc::default();
        let writer = {
            let logs = Arc::clone(&logs);
            move || LogCapture(Arc::clone(&logs))
        };
        let filter = [
            "info",
            "fluxer_devserver=off",
            "flaxative=trace",
            "flaxative_core=trace",
            "fluxer_api=trace",
            "fluxer_gateway=trace",
            "flaxative_platform=trace",
            "flaxative_ui=trace",
            "fluxer_proto=trace",
        ]
        .join(",");
        let subscriber = tracing_subscriber::fmt()
            .with_env_filter(filter)
            .with_writer(writer)
            .with_ansi(false)
            .finish();
        tracing::subscriber::set_global_default(subscriber).expect("one subscriber");
        logs
    })
}

struct LogCapture(Arc<Mutex<Vec<u8>>>);

impl Write for LogCapture {
    fn write(&mut self, buf: &[u8]) -> io::Result<usize> {
        self.0
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .extend_from_slice(buf);
        Ok(buf.len())
    }

    fn flush(&mut self) -> io::Result<()> {
        Ok(())
    }
}

/// Whether `text` holds `word` with no letter, digit or `_` on either side.
fn names_word(text: &str, word: &str) -> bool {
    let is_word = |c: char| c.is_ascii_alphanumeric() || c == '_';
    text.match_indices(word).any(|(at, _)| {
        let before = text[..at].chars().next_back();
        let after = text[at + word.len()..].chars().next();
        !before.is_some_and(is_word) && !after.is_some_and(is_word)
    })
}

// ---------------------------------------------------------------------------------------
// What reached a world

/// Whether `value` holds a `preset` or `preset_displayed` key at any depth.
fn has_preset_key(value: &Value) -> bool {
    match value {
        Value::Object(map) => map
            .iter()
            .any(|(key, value)| key.starts_with("preset") || has_preset_key(value)),
        Value::Array(items) => items.iter().any(has_preset_key),
        _ => false,
    }
}

/// Every request whose body names a preset.
fn preset_traffic(log: &RequestLog) -> Vec<String> {
    log.entries()
        .into_iter()
        .filter(|seen| seen.body.as_ref().is_some_and(has_preset_key))
        .map(|seen| format!("{} {} {:?}", seen.method, seen.path, seen.body))
        .collect()
}

/// The bodies of the user's saves in `guild` (`PUT /guilds/{g}/members/@me/cosmetics`), in
/// order, from `from` on.
fn saves(log: &RequestLog, guild: Snowflake, from: usize) -> Vec<Value> {
    let path = format!("/api/v1/guilds/{}/members/@me/cosmetics", guild.0);
    log.entries()
        .into_iter()
        .skip(from)
        .filter(|seen| seen.method == "PUT" && seen.path == path)
        .map(|seen| seen.body.unwrap_or(Value::Null))
        .collect()
}

/// The bodies of "everywhere" (`PUT /users/@me/cosmetics/everywhere`), from `from` on.
fn everywheres(log: &RequestLog, from: usize) -> Vec<Value> {
    log.entries()
        .into_iter()
        .skip(from)
        .filter(|seen| {
            seen.method == "PUT" && seen.path == "/api/v1/users/@me/cosmetics/everywhere"
        })
        .map(|seen| seen.body.unwrap_or(Value::Null))
        .collect()
}

// ---------------------------------------------------------------------------------------
// The store and the rows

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

/// The member list's rows as the window draws them.
fn rows(app: &App) -> Vec<main::MemberModel> {
    flaxative_ui::testing::whole_member_list(app)
        .into_iter()
        .flat_map(|group| group.members)
        .collect()
}

fn row(app: &App, user: Snowflake) -> Option<main::MemberModel> {
    rows(app).into_iter().find(|row| row.user_id == user)
}

/// The preset `user`'s row carries (none without the capability).
fn row_preset(app: &App, user: Snowflake) -> Option<PresetCode> {
    row(app, user)
        .and_then(|row| row.cosmetics)
        .and_then(|cosmetics| cosmetics.preset)
}

fn row_flag(app: &App, user: Snowflake) -> Option<FlagCode> {
    row(app, user)
        .and_then(|row| row.cosmetics)
        .and_then(|cosmetics| cosmetics.flag)
}

/// The picture banner `user`'s row carries.
fn row_banner(app: &App, user: Snowflake) -> bool {
    row(app, user)
        .and_then(|row| row.cosmetics)
        .is_some_and(|cosmetics| cosmetics.banner.is_some())
}

/// The preset `user`'s member object in `guild` holds, as `app` holds it (whatever the row
/// shows).
fn worn_preset(app: &App, guild: Snowflake, user: Snowflake) -> Option<PresetCode> {
    app.guilds
        .by_id
        .get(&guild)?
        .members
        .get(&user)?
        .cosmetics
        .as_ref()?
        .preset
}

fn worn_flag(app: &App, guild: Snowflake, user: Snowflake) -> Option<FlagCode> {
    app.guilds
        .by_id
        .get(&guild)?
        .members
        .get(&user)?
        .cosmetics
        .as_ref()?
        .flag
}

fn item<'a>(menu: &'a MenuModel, id: &str) -> Option<&'a MenuItem> {
    menu.groups.iter().flatten().find(|item| item.id.0 == id)
}

fn member_menu(app: &App, guild: Snowflake, user: Snowflake) -> MenuModel {
    menus::user(
        app,
        UserMenuContext {
            user_id: user,
            guild_id: Some(guild),
            channel_id: None,
            message: None,
        },
    )
}

// ---------------------------------------------------------------------------------------
// The rig: one client, its accounts signed in as the window signs them in

struct Rig {
    /// The UI's queue: the runtime stops when nobody holds it.
    _events: mpsc::Sender<CoreEvent>,
    handle: Handle,
}

impl Rig {
    /// A client under `home` whose first account signs in on `first` (its update feed too),
    /// its tokens in `tokens`: a second `Rig` on the same two is the client restarted.
    fn start_in(home: &Path, tokens: &Arc<MemoryTokenStore>, first: &DevServer) -> Rig {
        logs();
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

    async fn acts(&self, key: AccountKey, actions: Vec<UserAction>) {
        for action in actions {
            self.act(key, action).await;
        }
    }

    async fn click(&self, key: AccountKey, item: &MenuItem) {
        let MenuItemKind::Action(action) = &item.kind else {
            panic!("{} is not a plain row", item.label);
        };
        self.act(key, action.clone()).await;
    }

    fn client(&self) -> Arc<ClientSnapshot> {
        Arc::clone(&self.handle.client_snapshots().borrow())
    }

    /// The account's store now. Boxed, as every store snapshot here: a debug build's test
    /// thread has little stack.
    fn app(&self, key: AccountKey) -> Box<App> {
        Box::new(app_of(&self.client(), key).expect("the account").clone())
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

    /// Waits until `key`'s store satisfies `condition`; returns it.
    async fn wait_app(
        &self,
        key: AccountKey,
        what: &str,
        condition: impl Fn(&App) -> bool,
    ) -> Box<App> {
        let client = self
            .wait_for(what, |client| app_of(client, key).is_some_and(&condition))
            .await;
        Box::new(app_of(&client, key).expect("the account").clone())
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

    async fn front(&self, key: AccountKey) {
        self.send(ClientEvent::Client(ClientAction::BringToFront(key)))
            .await;
        self.wait_for("the account in front", |client| client.front == Some(key))
            .await;
    }

    /// Brings `key` to the front and opens #general of "Forked", whose member list (with the
    /// members' cosmetics) then arrives; waits for `users`' rows.
    async fn open(&self, key: AccountKey, users: &[Snowflake]) -> Box<App> {
        self.front(key).await;
        self.act(key, UserAction::SelectGuild(Some(FORKED))).await;
        self.act(key, UserAction::SelectChannel(GENERAL)).await;
        self.wait_app(key, "the member list", |app| {
            app.ui.selected_guild == Some(FORKED)
                && users.iter().all(|user| row(app, *user).is_some())
        })
        .await
    }
}

/// `settings.toml` lists `count` accounts: a restart finds them.
async fn records_saved(home: &Path, count: usize) {
    let path = Paths::under(home).config_dir.join("settings.toml");
    for _ in 0..200 {
        let text = std::fs::read_to_string(&path).unwrap_or_default();
        if text.matches("[[accounts]]").count() == count
            && text.matches("user_id = ").count() == count
        {
            return;
        }
        tokio::time::sleep(Duration::from_millis(50)).await;
    }
    panic!("settings.toml never listed {count} accounts");
}

// ---------------------------------------------------------------------------------------
// The window: "Edit community profile" as `flaxative_ui::app` drives it

struct Window {
    local: Local,
}

impl Window {
    /// Boxed: `Local` is large.
    fn new() -> Box<Self> {
        Box::new(Self {
            local: Local::default(),
        })
    }

    /// Opens "Edit community profile" of "Forked" as its menu row does, sends what the store is
    /// told (`OpenCosmeticsPicker`, then the sheet's loads), and waits for the user's own
    /// choices there (`GET …/members/@me/cosmetics`).
    async fn open_sheet(&mut self, rig: &Rig, key: AccountKey) -> Box<App> {
        let open = vec![UserAction::OpenCosmeticsPicker(FORKED)];
        community_profile::open_on(&mut self.local.account.community_profile, &open);
        rig.acts(key, open).await;
        self.sync(rig, key).await;
        rig.wait_app(key, "the user's own choices in Forked", |app| {
            app.cosmetics.my_guild.contains_key(&FORKED)
        })
        .await
    }

    /// One frame: what the sheet tells the store, sent.
    async fn sync(&mut self, rig: &Rig, key: AccountKey) {
        let app = rig.app(key);
        let actions = community_profile::sync(&mut self.local.account.community_profile, &app);
        rig.acts(key, actions).await;
    }

    /// A click in the picker; what it tells the store, sent and returned.
    async fn pick(&mut self, rig: &Rig, key: AccountKey, message: Pick) -> Vec<UserAction> {
        self.sync(rig, key).await;
        let app = rig.app(key);
        let actions = community_profile::update(
            &mut self.local.account.community_profile,
            Sheet::Picker(message),
            &app,
        );
        rig.acts(key, actions.clone()).await;
        actions
    }

    /// Whether the sheet shows "Built-in banners" for `app`.
    fn section_shown(&self, app: &App) -> bool {
        let cx = cosmetics_picker::Context {
            app,
            guild: Some(FORKED),
            state: &self.local.account.community_profile.picker,
            media: &self.local.media,
            fonts: None,
        };
        preset_picker::section(cx).is_some()
    }
}

/// The one write `actions` hold.
fn sent(actions: &[UserAction]) -> SetCosmetics {
    match actions {
        [UserAction::SaveCosmetics { choice, .. }] | [UserAction::CosmeticsEverywhere(choice)] => {
            *choice
        }
        other => panic!("not one write: {other:?}"),
    }
}

/// Picks `preset` in the open sheet and saves; waits for the user's own row to carry it.
async fn save_preset(rig: &Rig, window: &mut Window, key: AccountKey, preset: &str) {
    assert!(
        window
            .pick(rig, key, Pick::PickPreset(Some(code(preset))))
            .await
            .is_empty(),
        "a pick sends nothing"
    );
    let save = window.pick(rig, key, Pick::Save).await;
    assert_eq!(sent(&save).preset, Patch::Set(code(preset)), "{save:?}");
    rig.wait_app(key, "the user's row wears the preset", |app| {
        row_preset(app, ME) == Some(code(preset)) && !app.cosmetics.picker_saving()
    })
    .await;
}

// ---------------------------------------------------------------------------------------
// The tests

/// After the start, on a server with preset banners: the capability is the live READY's, the
/// rows carry what the members wear (a flag and a picture banner as before, hedy's none, since
/// the feature is off for her), and each code has its recipe except mallory's.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn the_rows_carry_their_presets_after_start() {
    let server = DevServer::spawn(&fixtures(), "cosmetics_presets");
    let home = tempfile::tempdir().expect("temp dir");
    let rig = Rig::start_in(home.path(), &Arc::default(), &server);
    let key = rig.sign_in(&server.instance_url, DEMO_LOGIN, true).await;
    let app = rig
        .open(key, &[ADA, RELAY, GRACE, LINUS, HEDY, ZOE, BOB, MALLORY])
        .await;
    assert!(app.session.preset_banners);
    assert!(app.preset_banners_shown() && app.preset_banners_live());
    for (user, wearing) in [
        (ADA, "ocean"),
        (GRACE, "gold"),
        (LINUS, "carbon"),
        (BOB, "starfield"),
        (MALLORY, UNKNOWN),
    ] {
        assert_eq!(row_preset(&app, user), Some(code(wearing)), "{wearing}");
        assert_eq!(row_flag(&app, user), None, "{wearing}");
    }
    for user in [ME, RELAY, HEDY, ZOE] {
        assert_eq!(row_preset(&app, user), None, "{user:?}");
    }
    assert_eq!(row_flag(&app, ZOE), Some(flag("CA-QC")));
    assert!(row_banner(&app, RELAY), "relay's picture as before");
    // ada's picture stays under her preset, as the fallback other apps draw.
    assert!(row_banner(&app, ADA));
    for wearing in ["ocean", "gold", "carbon", "starfield"] {
        assert!(catalogue::get(wearing).is_some(), "{wearing}");
    }
    rig.handle.shutdown().await;
}

/// Spec §2 items 2 and 3: a pick is a draft (nothing sent), "Save" sends `preset: "ocean"`,
/// the user's own row carries it, and a second account on the same world sees it on that row.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn pick_save_and_see_it() {
    let worlds = DevWorlds::spawn(&fixtures(), "cosmetics_presets_accounts");
    let home = tempfile::tempdir().expect("temp dir");
    let rig = Rig::start_in(home.path(), &Arc::default(), &worlds.first);
    let one = rig
        .sign_in(&worlds.first.instance_url, DEMO_LOGIN, true)
        .await;
    let two = rig
        .sign_in(&worlds.first.instance_url, SECOND_LOGIN, false)
        .await;
    let app = rig.open(two, &[ME, ADA]).await;
    assert_eq!(row_preset(&app, ME), None, "account 1 wears nothing yet");
    assert_eq!(row_preset(&app, ADA), Some(code("ocean")));

    let app = rig.open(one, &[ME]).await;
    let mut window = Window::new();
    window.open_sheet(&rig, one).await;
    assert!(window.section_shown(&app), "the section shows");
    let log = worlds.first.request_log();
    let before = log.entries().len();
    assert!(
        window
            .pick(&rig, one, Pick::PickPreset(Some(code("ocean"))))
            .await
            .is_empty()
    );
    assert_eq!(
        cosmetics_picker::preview_preset(
            &rig.app(one),
            &window.local.account.community_profile.picker,
            Some(FORKED)
        ),
        Some(code("ocean")),
        "the samples preview it"
    );
    assert!(
        saves(&log, FORKED, before).is_empty(),
        "nothing before Save"
    );
    let save = window.pick(&rig, one, Pick::Save).await;
    assert_eq!(sent(&save).preset, Patch::Set(code("ocean")));
    let app = rig
        .wait_app(one, "the save and its member update", |app| {
            row_preset(app, ME) == Some(code("ocean")) && !app.cosmetics.picker_saving()
        })
        .await;
    assert!(app.cosmetics.picker.error.is_none());
    let sent = saves(&log, FORKED, before);
    assert_eq!(sent.len(), 1, "{sent:?}");
    assert_eq!(sent[0]["preset"], Value::String("ocean".to_owned()));
    assert!(sent[0].get("flag").is_none(), "no flag was worn: {sent:?}");

    // Account 2 sees it.
    rig.wait_app(two, "account 1's preset on account 2", |app| {
        row_preset(app, ME) == Some(code("ocean"))
    })
    .await;
    rig.handle.shutdown().await;
}

/// Spec §2 item 6, end to end: a worn flag, then a preset picked and saved: the save sends
/// `flag: null` beside the preset (flags are live) and the row shows the preset alone.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn picking_a_preset_takes_the_flag_off() {
    let server = DevServer::spawn(&fixtures(), "cosmetics_presets");
    let home = tempfile::tempdir().expect("temp dir");
    let rig = Rig::start_in(home.path(), &Arc::default(), &server);
    let key = rig.sign_in(&server.instance_url, DEMO_LOGIN, true).await;
    rig.open(key, &[ME]).await;
    let mut window = Window::new();
    window.open_sheet(&rig, key).await;
    window.pick(&rig, key, Pick::FlagPick(flag("US-MD"))).await;
    let save = window.pick(&rig, key, Pick::Save).await;
    assert_eq!(sent(&save).flag, Patch::Set(flag("US-MD")));
    rig.wait_app(key, "the flag worn", |app| {
        row_flag(app, ME) == Some(flag("US-MD")) && !app.cosmetics.picker_saving()
    })
    .await;

    let log = server.request_log();
    let before = log.entries().len();
    window
        .pick(&rig, key, Pick::PickPreset(Some(code("borealis"))))
        .await;
    let save = window.pick(&rig, key, Pick::Save).await;
    let choice = sent(&save);
    assert_eq!(
        (choice.preset, choice.flag),
        (Patch::Set(code("borealis")), Patch::Clear)
    );
    let app = rig
        .wait_app(key, "the preset worn, the flag gone", |app| {
            row_preset(app, ME) == Some(code("borealis"))
                && row_flag(app, ME).is_none()
                && !app.cosmetics.picker_saving()
        })
        .await;
    assert_eq!(worn_flag(&app, FORKED, ME), None);
    let sent = saves(&log, FORKED, before);
    assert_eq!(sent.len(), 1, "{sent:?}");
    assert_eq!(sent[0]["preset"], "borealis");
    assert_eq!(sent[0]["flag"], Value::Null);
    assert!(sent[0].get("flag").is_some(), "flag: null is sent");
    rig.handle.shutdown().await;
}

/// The reverse: a worn preset, then a flag picked and saved: the row shows the flag alone, the
/// preset is gone from the member object too (the server keeps one).
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn picking_a_flag_takes_the_preset_off() {
    let server = DevServer::spawn(&fixtures(), "cosmetics_presets");
    let home = tempfile::tempdir().expect("temp dir");
    let rig = Rig::start_in(home.path(), &Arc::default(), &server);
    let key = rig.sign_in(&server.instance_url, DEMO_LOGIN, true).await;
    rig.open(key, &[ME]).await;
    let mut window = Window::new();
    window.open_sheet(&rig, key).await;
    save_preset(&rig, &mut window, key, "cobalt").await;

    window.pick(&rig, key, Pick::FlagPick(flag("JP"))).await;
    assert_eq!(
        cosmetics_picker::preview_preset(
            &rig.app(key),
            &window.local.account.community_profile.picker,
            Some(FORKED)
        ),
        None,
        "the draft drops the preset"
    );
    let save = window.pick(&rig, key, Pick::Save).await;
    assert_eq!(sent(&save).flag, Patch::Set(flag("JP")));
    let app = rig
        .wait_app(key, "the flag worn, the preset gone", |app| {
            row_flag(app, ME) == Some(flag("JP"))
                && row_preset(app, ME).is_none()
                && !app.cosmetics.picker_saving()
        })
        .await;
    assert_eq!(worn_preset(&app, FORKED, ME), None);
    rig.handle.shutdown().await;
}

/// Spec §2 item 7: "Use in all communities" carries the preset to every community; the
/// footer's "Remove" in "Forked" takes it off there (`preset: null`) and leaves the others.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn everywhere_and_remove() {
    let server = DevServer::spawn(&fixtures(), "cosmetics_presets");
    let home = tempfile::tempdir().expect("temp dir");
    let rig = Rig::start_in(home.path(), &Arc::default(), &server);
    let key = rig.sign_in(&server.instance_url, DEMO_LOGIN, true).await;
    rig.open(key, &[ME]).await;
    rig.wait_app(key, "Second Guild", |app| {
        app.guilds
            .by_id
            .get(&SECOND)
            .is_some_and(|record| !record.unavailable)
    })
    .await;
    let mut window = Window::new();
    window.open_sheet(&rig, key).await;
    let log = server.request_log();
    let before = log.entries().len();
    window
        .pick(&rig, key, Pick::PickPreset(Some(code("sunset"))))
        .await;
    let everywhere = window.pick(&rig, key, Pick::Everywhere).await;
    assert!(
        matches!(everywhere.as_slice(), [UserAction::CosmeticsEverywhere(choice)]
            if choice.preset == Patch::Set(code("sunset"))),
        "{everywhere:?}"
    );
    let app = rig
        .wait_app(key, "the everywhere answer and its updates", |app| {
            app.cosmetics.everywhere.is_some()
                && worn_preset(app, FORKED, ME) == Some(code("sunset"))
                && worn_preset(app, SECOND, ME) == Some(code("sunset"))
        })
        .await;
    assert!(app.cosmetics.everywhere.expect("the result").applied >= 2);
    let sent = everywheres(&log, before);
    assert_eq!(sent.len(), 1, "{sent:?}");
    assert_eq!(sent[0]["preset"], "sunset");

    // "Remove" in Forked.
    let before = log.entries().len();
    let remove = window.pick(&rig, key, Pick::Remove).await;
    assert_eq!(sent_choice_preset(&remove), Patch::Clear, "{remove:?}");
    let app = rig
        .wait_app(key, "the preset off in Forked", |app| {
            worn_preset(app, FORKED, ME).is_none()
                && row_preset(app, ME).is_none()
                && !app.cosmetics.picker_saving()
        })
        .await;
    assert_eq!(
        worn_preset(&app, SECOND, ME),
        Some(code("sunset")),
        "the other communities keep it"
    );
    let removed = saves(&log, FORKED, before);
    assert_eq!(removed.len(), 1, "{removed:?}");
    assert!(
        removed[0].get("preset").is_some_and(Value::is_null),
        "{removed:?}"
    );
    rig.handle.shutdown().await;
}

fn sent_choice_preset(actions: &[UserAction]) -> Patch<PresetCode> {
    sent(actions).preset
}

/// Spec §2 item 7: the owner's "Reset banner and font" on Linus, who wears only a preset: the
/// row is offered (a preset counts), keeps its text, and takes the preset off.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_moderator_reset_takes_it_off() {
    let server = DevServer::spawn(&fixtures(), "cosmetics_presets");
    let home = tempfile::tempdir().expect("temp dir");
    let rig = Rig::start_in(home.path(), &Arc::default(), &server);
    let key = rig.sign_in(&server.instance_url, DEMO_LOGIN, true).await;
    let app = rig.open(key, &[LINUS, ADA]).await;
    assert_eq!(row_preset(&app, LINUS), Some(code("carbon")));
    let menu = member_menu(&app, FORKED, LINUS);
    let reset = item(&menu, "reset-member-cosmetics").expect("Reset banner and font");
    assert_eq!(reset.label, menus::user::RESET_MEMBER_COSMETICS);
    rig.click(key, reset).await;
    let app = rig
        .wait_app(key, "Linus's preset off", |app| {
            worn_preset(app, FORKED, LINUS).is_none() && row_preset(app, LINUS).is_none()
        })
        .await;
    assert!(item(&member_menu(&app, FORKED, LINUS), "reset-member-cosmetics").is_none());
    // Nobody else's changed.
    assert_eq!(row_preset(&app, ADA), Some(code("ocean")));
    rig.handle.shutdown().await;
}

/// Spec §2 item 10: mallory's `zz_future` is carried (a code's shape), has no recipe, and her
/// row draws her picture banner ("Dunes"), never an error.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn an_unknown_code_shows_the_picture() {
    let server = DevServer::spawn(&fixtures(), "cosmetics_presets");
    let home = tempfile::tempdir().expect("temp dir");
    let rig = Rig::start_in(home.path(), &Arc::default(), &server);
    let key = rig.sign_in(&server.instance_url, DEMO_LOGIN, true).await;
    let app = rig.open(key, &[MALLORY, ADA]).await;
    let mallory = row(&app, MALLORY).expect("mallory's row");
    let cosmetics = mallory.cosmetics.as_ref().expect("her cosmetics");
    assert_eq!(cosmetics.preset, Some(code(UNKNOWN)));
    let still = cosmetics
        .banner
        .as_ref()
        .map(|banner| banner.still_1x.clone());
    assert!(
        still.is_some_and(|url| url.path().contains(&DUNES.0.to_string())),
        "her picture banner (\"Dunes\") is the fallback"
    );
    assert!(catalogue::get(UNKNOWN).is_none());
    let media = media::State::default();
    assert_eq!(
        member_list::row_preset(&mallory, ListKind::Community, &media),
        Some(Lookup::Unknown),
        "the row draws the picture banner"
    );
    // A known code with no raster yet keeps the banner too, while it is painted.
    let ada = row(&app, ADA).expect("ada's row");
    assert!(matches!(
        member_list::row_preset(&ada, ListKind::Community, &media),
        Some(Lookup::Pending)
    ));
    rig.handle.shutdown().await;
}

/// A worn preset survives a restart: the client starts again on the same home and tokens,
/// signs in again, and the rows (the user's and the others') carry the same presets from the
/// new live READY.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_restart_shows_the_same() {
    let server = DevServer::spawn(&fixtures(), "cosmetics_presets");
    let home = tempfile::tempdir().expect("temp dir");
    let tokens: Arc<MemoryTokenStore> = Arc::default();
    let rig = Rig::start_in(home.path(), &tokens, &server);
    let key = rig.sign_in(&server.instance_url, DEMO_LOGIN, true).await;
    rig.open(key, &[ME, ADA]).await;
    let mut window = Window::new();
    window.open_sheet(&rig, key).await;
    save_preset(&rig, &mut window, key, "ember").await;
    records_saved(home.path(), 1).await;
    rig.handle.shutdown().await;

    let rig = Rig::start_in(home.path(), &tokens, &server);
    let client = rig
        .wait_for("the account live again", |client| {
            client.accounts.len() == 1 && client.accounts.iter().all(|(_, app)| live(app))
        })
        .await;
    let key = client.accounts[0].0;
    let app = rig.open(key, &[ME, ADA]).await;
    assert!(app.preset_banners_live());
    assert_eq!(row_preset(&app, ME), Some(code("ember")));
    assert_eq!(row_preset(&app, ADA), Some(code("ocean")));
    rig.handle.shutdown().await;
}

/// Review Focus 1, spec §2 item 9: on a server without preset banners (`cosmetics_flags`, the
/// fork before the deploy; upstream has no member cosmetics at all), the same walk: no row
/// carries a preset, the picker has no section and ignores a pick, Save, "Use in all
/// communities", "Remove" and the moderator reset send no `preset`, and a stale view's preset
/// writes are dropped by the gate. The request log holds no body with `preset`.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn upstream_server_gets_no_preset() {
    let server = DevServer::spawn(&fixtures(), "cosmetics_flags");
    let home = tempfile::tempdir().expect("temp dir");
    let rig = Rig::start_in(home.path(), &Arc::default(), &server);
    let key = rig.sign_in(&server.instance_url, DEMO_LOGIN, true).await;
    let app = rig.open(key, &[ME, ADA, ZOE]).await;
    assert!(!app.session.preset_banners);
    assert!(!app.preset_banners_shown() && !app.preset_banners_live());
    assert!(app.flag_banners_live(), "flags are there");
    assert!(rows(&app).iter().all(|row| {
        row.cosmetics
            .as_ref()
            .is_none_or(|cosmetics| cosmetics.preset.is_none())
    }));

    let mut window = Window::new();
    let app = window.open_sheet(&rig, key).await;
    assert!(!window.section_shown(&app), "no section");
    assert!(
        window
            .pick(&rig, key, Pick::PickPreset(Some(code("ocean"))))
            .await
            .is_empty()
    );
    assert_eq!(
        window.local.account.community_profile.picker.preset, None,
        "the pick is ignored"
    );
    // A flag, saved: no `preset` beside it.
    window.pick(&rig, key, Pick::FlagPick(flag("SE"))).await;
    let save = window.pick(&rig, key, Pick::Save).await;
    assert_eq!(sent(&save).preset, Patch::Keep);
    rig.wait_app(key, "the flag worn", |app| {
        row_flag(app, ME) == Some(flag("SE")) && !app.cosmetics.picker_saving()
    })
    .await;
    let everywhere = window.pick(&rig, key, Pick::Everywhere).await;
    assert_eq!(sent(&everywhere).preset, Patch::Keep);
    rig.wait_app(key, "the everywhere answer", |app| {
        app.cosmetics.everywhere.is_some()
    })
    .await;
    let remove = window.pick(&rig, key, Pick::Remove).await;
    assert_eq!(sent(&remove).preset, Patch::Keep);
    rig.wait_app(key, "the flag off", |app| {
        row_flag(app, ME).is_none() && !app.cosmetics.picker_saving()
    })
    .await;
    // The moderator reset on ada.
    let app = rig.app(key);
    let menu = member_menu(&app, FORKED, ADA);
    let reset = item(&menu, "reset-member-cosmetics").expect("the reset row");
    rig.click(key, reset).await;
    rig.wait_app(key, "ada reset", |app| {
        worn_flag(app, FORKED, ADA).is_none()
    })
    .await;

    // What a stale view could still send: the gate strips the preset and drops what is left
    // with nothing.
    let stale = SetCosmetics {
        nameplate_id: Patch::Keep,
        name_font_id: Patch::Keep,
        personal_nameplate_id: Patch::Keep,
        flag: Patch::Keep,
        preset: Patch::Set(code("ocean")),
    };
    rig.act(
        key,
        UserAction::SaveCosmetics {
            guild: FORKED,
            choice: stale,
        },
    )
    .await;
    rig.act(key, UserAction::CosmeticsEverywhere(stale)).await;
    rig.act(
        key,
        UserAction::SaveCosmetics {
            guild: FORKED,
            choice: SetCosmetics {
                preset: Patch::Clear,
                name_font_id: Patch::Clear,
                ..stale
            },
        },
    )
    .await;
    // The last one leaves with its font part alone.
    let log = server.request_log();
    let path = format!("/api/v1/guilds/{}/members/@me/cosmetics", FORKED.0);
    for _ in 0..200 {
        if log.entries().iter().any(|seen| {
            seen.method == "PUT"
                && seen.path == path
                && seen
                    .body
                    .as_ref()
                    .is_some_and(|body| body.get("name_font_id").is_some_and(Value::is_null))
        }) {
            break;
        }
        tokio::time::sleep(Duration::from_millis(50)).await;
    }
    rig.wait_app(key, "the writes answered", |app| {
        !app.cosmetics.picker_saving()
    })
    .await;
    assert_eq!(preset_traffic(&log), Vec::<String>::new());
    let app = rig.app(key);
    assert!(rows(&app).iter().all(|row| {
        row.cosmetics
            .as_ref()
            .is_none_or(|cosmetics| cosmetics.preset.is_none())
    }));
    rig.handle.shutdown().await;
}

/// Two accounts in one client, one on a server with preset banners and one on a server
/// without (`cosmetics_flags` on `localhost`): each has its own capability, the first's section
/// and rows have presets and its save sends one, the second's have none and its server gets no
/// `preset`, whichever account is in front.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn two_accounts_one_with_presets() {
    let worlds = DevWorlds::spawn(&fixtures(), "cosmetics_presets_accounts");
    let home = tempfile::tempdir().expect("temp dir");
    let rig = Rig::start_in(home.path(), &Arc::default(), &worlds.first);
    let with = rig
        .sign_in(&worlds.first.instance_url, DEMO_LOGIN, true)
        .await;
    let without = rig
        .sign_in(&worlds.second.instance_url, DEMO_LOGIN, false)
        .await;

    let app = rig.open(without, &[ADA, ME]).await;
    assert!(!app.preset_banners_shown());
    assert_eq!(row_preset(&app, ADA), None);
    let mut other = Window::new();
    let app = other.open_sheet(&rig, without).await;
    assert!(!other.section_shown(&app));

    let app = rig.open(with, &[ADA, ME]).await;
    assert!(app.preset_banners_live());
    assert_eq!(row_preset(&app, ADA), Some(code("ocean")));
    let mut window = Window::new();
    window.open_sheet(&rig, with).await;
    assert!(window.section_shown(&rig.app(with)));
    save_preset(&rig, &mut window, with, "gold").await;

    // The other account, in front again, is unchanged.
    let app = rig.open(without, &[ADA, ME]).await;
    assert!(!app.preset_banners_shown());
    assert_eq!(row_preset(&app, ME), None);
    assert!(
        other
            .pick(&rig, without, Pick::PickPreset(Some(code("gold"))))
            .await
            .is_empty()
    );
    assert_eq!(other.local.account.community_profile.picker.preset, None);
    assert_eq!(
        preset_traffic(&worlds.second.request_log()),
        Vec::<String>::new()
    );
    assert!(!preset_traffic(&worlds.first.request_log()).is_empty());
    rig.handle.shutdown().await;
}

/// Spec §8: a walk that wears, sees, spreads and removes presets, then the client's whole log
/// (every test of this binary, at `trace` for its own crates) names no worn code.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn the_log_names_no_code() {
    let worlds = DevWorlds::spawn(&fixtures(), "cosmetics_presets_accounts");
    let home = tempfile::tempdir().expect("temp dir");
    let rig = Rig::start_in(home.path(), &Arc::default(), &worlds.first);
    let one = rig
        .sign_in(&worlds.first.instance_url, DEMO_LOGIN, true)
        .await;
    let two = rig
        .sign_in(&worlds.first.instance_url, SECOND_LOGIN, false)
        .await;
    rig.open(two, &[ME, ADA, MALLORY]).await;
    rig.open(one, &[ME, ADA, MALLORY]).await;
    let mut window = Window::new();
    window.open_sheet(&rig, one).await;
    save_preset(&rig, &mut window, one, "starfield").await;
    window
        .pick(&rig, one, Pick::PickPreset(Some(code("cobalt"))))
        .await;
    window.pick(&rig, one, Pick::Everywhere).await;
    rig.wait_app(one, "the everywhere answer", |app| {
        app.cosmetics.everywhere.is_some() && worn_preset(app, FORKED, ME) == Some(code("cobalt"))
    })
    .await;
    rig.wait_app(two, "account 1's preset on account 2", |app| {
        row_preset(app, ME) == Some(code("cobalt"))
    })
    .await;
    window.pick(&rig, one, Pick::Remove).await;
    rig.wait_app(one, "removed", |app| worn_preset(app, FORKED, ME).is_none())
        .await;
    rig.handle.shutdown().await;

    let text = String::from_utf8_lossy(&logs().lock().unwrap_or_else(PoisonError::into_inner))
        .into_owned();
    assert!(text.contains("flaxative"), "the run logged nothing");
    for worn in WORN {
        let line = text.lines().find(|line| names_word(line, worn));
        assert!(
            line.is_none(),
            "a worn code in the log: {:?}",
            line.map(|line| line.replace(worn, "<code>"))
        );
    }
}
