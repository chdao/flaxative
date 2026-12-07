//! Member list ranges, end to end (member list ranges plan, Task 10; spec §2, §10): the whole
//! client, in-process, against the devserver's large lists (`member_list_large`: 6,000
//! members, 3,007 rows; `member_list_stall`: the same on a server that coalesces op 14 for
//! 400 ms; `member_list_offline`: 1,500 members with "Offline" listed). Tokens live in a
//! `MemoryTokenStore`, files under `Paths::under(tempdir)`; the voice room and sound devices are
//! the fakes. No window, keyring or desktop; nothing here names the live instance.
//!
//! The window is the shell itself, without a display ([`TestDaemon`]): it is handed every
//! snapshot the runtime publishes and the member list's scroll messages
//! (`main::Message::MemberListScrolled`, what the list's scrollable sends), and its post-update
//! pass tells the account the row window (`member_list::report_shown`), as the window does.
//! What the list draws is read from the same model the view draws
//! (`main::model_with` at the viewport the shell was told). Each wait is on a condition, with a
//! limit of [`LIMIT`]; a few waits are bounded tighter, where spec §2 names a time.
//!
//! - `the_large_list_opens_with_one_range`
//! - `scrolling_to_the_end_loads_every_page_passed` (spec §14's risk: the 132,000 px list
//!   scrolled to its last row)
//! - `a_jump_to_the_middle_loads_within_a_second`
//! - `back_at_the_top_nothing_is_asked`
//! - `a_change_deep_in_the_list_shows_when_scrolled_there`
//! - `the_stall_scenario_recovers`
//! - `the_offline_scenario_scrolls_into_offline`
//! - `another_channel_and_back_keeps_the_list_usable`
//! - `the_log_names_no_member`

#![cfg(feature = "devserver")]

use std::collections::BTreeSet;
use std::io::{self, Write};
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex, OnceLock, PoisonError};
use std::time::{Duration, Instant};

use flaxative::{ClientSnapshot, Config, Handle, Runtime, VoiceBackend};
use flaxative_audio::NullHost;
use flaxative_core::{AccountKey, App, Auth, ClientEvent, CoreEvent, UserAction};
use flaxative_platform::{MemoryTokenStore, Paths, TokenStore};
use flaxative_ui::UiMessage;
use flaxative_ui::app::{Services, TestDaemon};
use flaxative_ui::screens::main::member_list::{self, MemberViewport};
use flaxative_ui::screens::main::{self, MemberListModel, Members, RowModel};
use flaxative_ui::shell::WindowSystem;
use flaxative_voice::FakeRoom;
use fluxer_devserver::{DEMO_LOGIN, DEMO_PASSWORD, DevServer};
use fluxer_proto::gateway::MemberListRange;
use fluxer_proto::{Snowflake, UserStatus};
use secrecy::SecretString;
use tokio::sync::{mpsc, watch};

const FORKED: Snowflake = Snowflake(1_554_245_914_976_059_392);
const GENERAL: Snowflake = Snowflake(1_554_245_923_565_993_984);
/// Another text channel of "Forked"; the devserver lists every member in every channel.
const STAFF: Snowflake = Snowflake(1_554_245_927_860_961_281);
/// `member5002`, deep in "Online": the scenario's timeline turns them dnd two seconds in.
const DEEP: Snowflake = Snowflake(1_558_000_000_000_005_002);
const DEEP_ROW: u64 = 2_684;
/// `member_list_large`'s rows: four headers and 3,003 members.
const LARGE_ROWS: u64 = 3_007;
/// The viewport's height: a window of 800 px shows about 18 rows; its buffer is 10 rows.
const HEIGHT: f32 = 800.0;
/// How far one scroll step moves the viewport.
const STEP_PX: f32 = 2_000.0;
/// The longest any condition is waited for.
const LIMIT: Duration = Duration::from_secs(10);
const RESIDENT: MemberListRange = MemberListRange(0, 99);

fn fixtures() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).join("../../fixtures")
}

// ---- the log ------------------------------------------------------------------------------

/// Everything the client logs, at `trace` for its own crates (third-party crates at `info`),
/// from every thread of every test of this binary. The devserver's own log is the server's,
/// not the client's, and is left out.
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

fn log_text() -> String {
    String::from_utf8_lossy(&logs().lock().unwrap_or_else(PoisonError::into_inner)).into_owned()
}

/// The first place `text` names a generated member: an id (`1558000000000000000 + n`), a
/// display name (`Member 0042`, `member 0042`) or a username (`member0042`).
fn generated_member_in(text: &str) -> Option<String> {
    if let Some(at) = text.find("155800000000000") {
        return Some(text[at..].chars().take(19).collect());
    }
    let bytes = text.as_bytes();
    text.match_indices("ember").find_map(|(at, _)| {
        let mut next = at + "ember".len();
        if bytes.get(next) == Some(&b' ') {
            next += 1;
        }
        let digits = bytes.get(next..next + 4)?;
        digits
            .iter()
            .all(u8::is_ascii_digit)
            .then(|| text[at..next + 4].to_owned())
    })
}

#[test]
fn generated_member_in_finds_ids_and_names_only() {
    assert!(generated_member_in("user 1558000000000005002 joined").is_some());
    assert!(generated_member_in("row of Member 0042").is_some());
    assert!(generated_member_in("member 0042").is_some());
    assert!(generated_member_in("member0042").is_some());
    assert!(generated_member_in("member list of 1554245914976059392 [0, 99]").is_none());
    assert!(generated_member_in("member_list ranges: 2000").is_none());
    assert!(generated_member_in("role 1558100000000000001").is_none());
}

// ---- the rig ------------------------------------------------------------------------------

fn app_of(client: &ClientSnapshot, key: AccountKey) -> Option<Arc<App>> {
    client
        .accounts
        .iter()
        .find(|(listed, _)| *listed == key)
        .map(|(_, app)| Arc::clone(app))
}

/// The account's live `READY` is in.
fn live(app: &App) -> bool {
    matches!(app.session.auth, Auth::LoggedIn { .. })
        && !app.stale
        && app.guilds.by_id.contains_key(&FORKED)
}

/// The window has no sound files to read.
struct NoFiles;

impl flaxative_ui::files::SoundFileReader for NoFiles {
    fn read(
        &self,
        _path: PathBuf,
        _max_bytes: usize,
    ) -> iced::futures::future::BoxFuture<
        'static,
        Result<flaxative_core::voice::SoundBytes, flaxative_ui::files::FileError>,
    > {
        Box::pin(async { Err(flaxative_ui::files::FileError::Unsupported) })
    }
}

/// One client signed in on the devserver, and its window: the shell without a display.
struct Rig {
    /// The UI's queue: the runtime stops when nobody holds it.
    _events: mpsc::Sender<CoreEvent>,
    handle: Handle,
    daemon: TestDaemon,
    snapshots: watch::Receiver<Arc<ClientSnapshot>>,
    /// The member list's view-local state as the shell holds it: the same scroll messages.
    list: member_list::State,
    key: AccountKey,
    _home: tempfile::TempDir,
}

impl Rig {
    /// A client signed in as `demo` on `server`, its window showing it.
    async fn start(server: &DevServer) -> Rig {
        logs();
        let home = tempfile::tempdir().expect("temp dir");
        let tokens = Arc::new(MemoryTokenStore::new());
        let (room, _room) = FakeRoom::new();
        let (host, audio) = NullHost::new();
        let config = Config {
            update_feed_base: Some(server.update_feed().feed_base()),
            audio_null: true,
            ..Config::default()
        };
        let (events, _applied, handle) = Runtime::new(config, Paths::under(home.path()))
            .with_default_instance(server.instance_url.clone())
            .with_token_store(Arc::clone(&tokens) as Arc<dyn TokenStore>)
            .with_voice_backend(VoiceBackend::paced_null(room, host, audio))
            .start();
        let services = Services::new(Arc::new(NoFiles), flaxative_video::FrameBus::new());
        let daemon = TestDaemon::boot(
            handle.client_snapshots(),
            handle.client_events(),
            services,
            WindowSystem::X11,
        );
        let key = sign_in(&handle, server).await;
        Rig {
            _events: events,
            snapshots: handle.client_snapshots(),
            handle,
            daemon,
            list: member_list::State::default(),
            key,
            _home: home,
        }
    }

    async fn act(&self, action: UserAction) {
        self.handle
            .client_events()
            .send(ClientEvent::Account(self.key, CoreEvent::User(action)))
            .await
            .expect("the runtime is running");
    }

    /// The account's store as last published.
    fn app(&self) -> Arc<App> {
        app_of(&self.snapshots.borrow(), self.key).expect("the account")
    }

    /// Hands the window every snapshot the runtime publishes, as its subscription does, until
    /// `condition` holds for the account's store and the list's state; returns that store.
    /// Panics after `limit`.
    async fn until(
        &mut self,
        what: &str,
        limit: Duration,
        condition: impl Fn(&App, &member_list::State) -> bool,
    ) -> Arc<App> {
        let deadline = Instant::now() + limit;
        loop {
            let client = Arc::clone(&self.snapshots.borrow_and_update());
            self.daemon.update(UiMessage::Snapshot(Arc::clone(&client)));
            if let Some(app) = app_of(&client, self.key)
                && condition(&app, &self.list)
            {
                return app;
            }
            let left = deadline.saturating_duration_since(Instant::now());
            match tokio::time::timeout(left, self.snapshots.changed()).await {
                Ok(Ok(())) => {}
                Ok(Err(_)) => panic!("the runtime stopped while waiting for: {what}"),
                Err(_) => panic!("timed out after {limit:?} waiting for: {what}"),
            }
        }
    }

    /// The list's scrollable reports `offset_y` (cut to the content, as a scrollable's
    /// offset is): the shell is told, and so is the core, by the shell's post-update pass.
    fn scroll(&mut self, offset_y: f32) {
        let app = self.app();
        let list = community(&app, &self.list);
        let content = list.metrics(self.list.expansion()).content_height();
        let offset_y = offset_y.clamp(0.0, (content - HEIGHT).max(0.0));
        let viewport = MemberViewport {
            offset_y,
            height: HEIGHT,
        };
        self.list.scrolled(viewport);
        self.daemon
            .update(UiMessage::Main(main::Message::MemberListScrolled(viewport)));
    }

    /// Scrolls so that `row` is the first row of the viewport.
    fn scroll_to_row(&mut self, row: u64) {
        let app = self.app();
        let list = community(&app, &self.list);
        let top = list.metrics(self.list.expansion()).row_top(row);
        self.scroll(top);
    }

    /// Opens "Forked" `channel` and waits for the first rows of its list.
    async fn open(&mut self, channel: Snowflake) -> Arc<App> {
        self.act(UserAction::SelectGuild(Some(FORKED))).await;
        self.act(UserAction::SelectChannel(channel)).await;
        self.until("the list's first rows", LIMIT, |app, _| {
            list_of(app, channel).is_some()
        })
        .await;
        // The scrollable's first redraw reports its viewport.
        self.scroll(0.0);
        self.until("the list's first rows", LIMIT, |app, state| {
            list_of(app, channel).is_some() && shows_members(app, state)
        })
        .await
    }

    /// Waits until the rows of the viewport are members (or headers).
    async fn until_shown(&mut self, what: &str, limit: Duration) -> Arc<App> {
        self.until(what, limit, shows_members).await
    }
}

/// Signs in as `demo` at the login screen; waits for its live `READY`; returns its key.
async fn sign_in(handle: &Handle, server: &DevServer) -> AccountKey {
    let mut snapshots = handle.client_snapshots();
    let client = tokio::time::timeout(
        LIMIT,
        snapshots.wait_for(|client| client.accounts.is_empty() && client.adding.is_some()),
    )
    .await
    .expect("the login screen in time")
    .expect("the runtime is running");
    let adding = client.adding.as_ref().map(|(key, _)| *key).expect("adding");
    drop(client);
    for action in [
        UserAction::SetInstance(server.instance_url.clone()),
        UserAction::SubmitLogin {
            login: DEMO_LOGIN.to_owned(),
            password: SecretString::from(DEMO_PASSWORD),
        },
    ] {
        handle
            .client_events()
            .send(ClientEvent::Account(adding, CoreEvent::User(action)))
            .await
            .expect("the runtime is running");
    }
    tokio::time::timeout(
        LIMIT,
        snapshots.wait_for(|client| {
            client.adding.is_none() && app_of(client, adding).is_some_and(|app| live(&app))
        }),
    )
    .await
    .expect("signed in in time")
    .expect("the runtime is running");
    adding
}

// ---- what the window shows ----------------------------------------------------------------

/// The core's member list of "Forked", if it is `channel`'s and the server has sent it.
fn list_of(app: &App, channel: Snowflake) -> Option<&flaxative_core::member_list::MemberList> {
    app.member_lists
        .get(FORKED)
        .filter(|list| list.channel_id == channel)
}

/// The community list the window draws, at the viewport `state` holds.
fn community(app: &App, state: &member_list::State) -> MemberListModel {
    match main::model_with(app, state).members {
        Some(Members::Community(list)) => list,
        other => panic!("no community list: {other:?}"),
    }
}

/// The rows at the viewport's edges, both included.
fn visible(list: &MemberListModel, state: &member_list::State) -> (u64, u64) {
    list.metrics(state.expansion()).visible(state.viewport())
}

/// Whether every row of the viewport is a member or a header (none a placeholder). The rows
/// drawn beyond the viewport (the render window, up to 512 px either side) can reach a page
/// outside the ranges, past the buffer, and stay placeholders there, as the original's do.
fn shows_members(app: &App, state: &member_list::State) -> bool {
    let list = community(app, state);
    let total = list.metrics(state.expansion()).total_rows();
    let (first, last) = visible(&list, state);
    total > 0
        && (first..=last.min(total - 1)).all(|row| {
            matches!(
                list.row(row),
                Some(RowModel::Header(_) | RowModel::Member(_))
            )
        })
}

/// Whether a row of the viewport is a placeholder.
fn shows_placeholders(app: &App, state: &member_list::State) -> bool {
    let list = community(app, state);
    let (first, last) = visible(&list, state);
    (first..=last).any(|row| matches!(list.row(row), Some(RowModel::Placeholder)))
}

/// The rows of "Forked"'s list the client holds.
fn held(app: &App) -> usize {
    app.member_lists
        .by_guild
        .get(&FORKED)
        .map_or(0, |list| list.rows.len())
}

/// The ranges of every op 14 the devserver received for `channel`'s list, in order.
fn requests(server: &DevServer, channel: Snowflake) -> Vec<Vec<MemberListRange>> {
    server
        .member_list_requests()
        .into_iter()
        .filter(|(guild, listed, _)| *guild == FORKED && *listed == channel)
        .map(|(_, _, ranges)| ranges)
        .collect()
}

fn page(n: u64) -> MemberListRange {
    MemberListRange(n * 100, n * 100 + 99)
}

/// A request as the client builds them: `[0, 99]` first, then 100-row pages, at most ten.
fn well_formed(ranges: &[MemberListRange]) -> bool {
    ranges.len() <= 10
        && ranges.first() == Some(&RESIDENT)
        && ranges
            .iter()
            .all(|range| range.0 % 100 == 0 && range.1 == range.0 + 99)
}

// ---- the tests ----------------------------------------------------------------------------

/// Opening "Forked" asks for `[[0, 99]]` once; the first screen is the list's first rows,
/// every group's header and count known though most of its rows are not.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn the_large_list_opens_with_one_range() {
    let server = DevServer::spawn(&fixtures(), "member_list_large");
    let mut rig = Rig::start(&server).await;
    rig.open(GENERAL).await;
    // Past the settle (50 ms) of the viewport the window reported: nothing more is asked.
    tokio::time::sleep(Duration::from_millis(300)).await;
    let app = rig.until_shown("the list", LIMIT).await;
    assert_eq!(requests(&server, GENERAL), vec![vec![RESIDENT]]);
    assert_eq!(app.member_lists.desired(FORKED), [RESIDENT]);

    let list = community(&app, &rig.list);
    let headers: Vec<(&str, u64)> = list
        .headers
        .iter()
        .map(|header| (header.label.as_str(), header.count))
        .collect();
    assert_eq!(
        headers,
        [
            ("Staff", 29),
            ("Regulars", 990),
            ("Moderators", 41),
            ("Online", 1_943)
        ]
    );
    let metrics = list.metrics(rig.list.expansion());
    assert_eq!(metrics.total_rows(), LARGE_ROWS);
    assert_eq!(list.row(0), Some(&RowModel::Header(0)));
    let (first, last) = visible(&list, &rig.list);
    assert_eq!(first, 0);
    assert!(last >= 1, "rows under the Activity section: {last}");
    assert!(
        (1..=last).all(|row| matches!(list.row(row), Some(RowModel::Member(_)))),
        "the first screen is members"
    );
    assert!(held(&app) <= 100, "{} rows held", held(&app));
}

/// The viewport moved in 2,000 px steps from the top of the 132,000 px list to its bottom,
/// each step waited for until its rows are members: every page passed is asked for, in
/// requests of at most ten ranges led by `[0, 99]`, the client never holds more than 400 rows,
/// and the last row is shown at the end.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn scrolling_to_the_end_loads_every_page_passed() {
    let server = DevServer::spawn(&fixtures(), "member_list_large");
    let mut rig = Rig::start(&server).await;
    let app = rig.open(GENERAL).await;
    let content = community(&app, &rig.list)
        .metrics(rig.list.expansion())
        .content_height();
    assert!(content > 130_000.0, "the content's height: {content}");
    let bottom = content - HEIGHT;

    let mut offset = 0.0;
    let mut steps = 0;
    while offset < bottom {
        offset = (offset + STEP_PX).min(bottom);
        rig.scroll(offset);
        let app = rig
            .until_shown(&format!("the rows at {offset} px"), LIMIT)
            .await;
        assert!(held(&app) <= 400, "{} rows held at {offset} px", held(&app));
        steps += 1;
    }
    assert!(steps >= 60, "{steps} steps");

    let app = rig.app();
    let list = community(&app, &rig.list);
    let (_, last) = visible(&list, &rig.list);
    assert_eq!(last, LARGE_ROWS - 1, "the last row is in the viewport");
    assert!(matches!(
        list.row(LARGE_ROWS - 1),
        Some(RowModel::Member(_))
    ));
    let metrics = list.metrics(rig.list.expansion());
    assert!(
        metrics.row_top(LARGE_ROWS) <= rig.list.viewport().offset_y + HEIGHT,
        "the last row's bottom is on screen"
    );

    let requests = requests(&server, GENERAL);
    assert!(
        requests.iter().all(|ranges| well_formed(ranges)),
        "{requests:?}"
    );
    let asked: BTreeSet<MemberListRange> = requests.iter().flatten().copied().collect();
    let every: BTreeSet<MemberListRange> = (0..=(LARGE_ROWS - 1) / 100).map(page).collect();
    assert_eq!(asked, every, "every page passed is asked for");
}

/// A jump from the top to the middle of the list (where "Online" starts, row 1,063) fills the
/// rows shown within a second; the header shows its name and full count.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_jump_to_the_middle_loads_within_a_second() {
    let server = DevServer::spawn(&fixtures(), "member_list_large");
    let mut rig = Rig::start(&server).await;
    rig.open(GENERAL).await;
    rig.scroll_to_row(1_055);
    let jumped = Instant::now();
    assert!(
        shows_placeholders(&rig.app(), &rig.list),
        "the middle is not loaded before the jump"
    );
    let app = rig.until_shown("the middle of the list", LIMIT).await;
    let took = jumped.elapsed();
    assert!(
        took <= Duration::from_secs(1),
        "the middle loaded in {took:?}"
    );

    let list = community(&app, &rig.list);
    let (first, last) = visible(&list, &rig.list);
    assert!((first..=last).contains(&1_063), "{first}..={last}");
    let Some(RowModel::Header(header)) = list.row(1_063) else {
        panic!("row 1,063 is a header: {:?}", list.row(1_063));
    };
    assert_eq!(list.headers[*header].label, "Online");
    assert_eq!(list.headers[*header].count, 1_943);
}

/// Back at the top the first rows are members at once (`[0, 99]` is never dropped), and no
/// page is asked for to show them.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn back_at_the_top_nothing_is_asked() {
    let server = DevServer::spawn(&fixtures(), "member_list_large");
    let mut rig = Rig::start(&server).await;
    rig.open(GENERAL).await;
    rig.scroll_to_row(2_000);
    rig.until_shown("row 2,000", LIMIT).await;
    let before = requests(&server, GENERAL).len();

    rig.scroll(0.0);
    assert!(
        shows_members(&rig.app(), &rig.list),
        "the first rows are members the moment the viewport is there"
    );
    // Past the settle: the ranges narrowed to `[0, 99]`, which the server answers with nothing.
    tokio::time::sleep(Duration::from_millis(300)).await;
    let app = rig.until_shown("the top", LIMIT).await;
    let after = requests(&server, GENERAL);
    assert!(
        after[before..].iter().all(|ranges| *ranges == [RESIDENT]),
        "{:?}",
        &after[before..]
    );
    assert_eq!(app.member_lists.desired(FORKED), [RESIDENT]);
    assert!(held(&app) <= 100, "{} rows held", held(&app));
}

/// The scenario's timeline turns `member5002` (row 2,684) dnd: their row shows it once the
/// list is scrolled there, and not before (the client does not hold it at the top).
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_change_deep_in_the_list_shows_when_scrolled_there() {
    let server = DevServer::spawn(&fixtures(), "member_list_large");
    let mut rig = Rig::start(&server).await;
    let app = rig.open(GENERAL).await;
    assert!(
        list_of(&app, GENERAL)
            .and_then(|list| list.row(DEEP_ROW))
            .is_none(),
        "the deep row is not held at the top"
    );
    rig.scroll_to_row(DEEP_ROW - 5);
    let app = rig
        .until("member5002 dnd in their row", LIMIT, |app, state| {
            community(app, state).members().any(|(row, member)| {
                row == DEEP_ROW && member.user_id == DEEP && member.status == UserStatus::Dnd
            })
        })
        .await;
    assert!(shows_members(&app, &rig.list));
}

/// `member_list_stall` (the server merges requests 400 ms apart): page 20, then page 21 within
/// the server's window, then page 20 again after it. The server holds page 20 from the merge
/// and answers the return with nothing; its rows are placeholders, and members within 4 s
/// without any other action: the client asked without page 20, then with it (spec §6.4).
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn the_stall_scenario_recovers() {
    let server = DevServer::spawn(&fixtures(), "member_list_stall");
    let mut rig = Rig::start(&server).await;
    rig.open(GENERAL).await;
    // The timeline's step (two seconds in) re-sends every range the server holds, which would
    // fill page 20 by chance: it is waited for. It also puts the opening request's window
    // well behind.
    rig.until("the timeline's step", LIMIT, |app, _| {
        app.presence.status(DEEP) == UserStatus::Dnd
    })
    .await;

    rig.scroll_to_row(2_040);
    rig.until_shown("page 20", LIMIT).await;
    // Within the window the page 20 request opened: merged, answered at the window's end.
    rig.scroll_to_row(2_140);
    rig.until_shown("page 21", LIMIT).await;
    assert_eq!(
        requests(&server, GENERAL),
        [
            vec![RESIDENT],
            vec![RESIDENT, page(20)],
            vec![RESIDENT, page(21)]
        ]
    );

    rig.scroll_to_row(2_040);
    let back = Instant::now();
    assert!(
        shows_placeholders(&rig.app(), &rig.list),
        "page 20 was dropped when page 21 was shown"
    );
    let app = rig.until_shown("page 20 again", LIMIT).await;
    let took = back.elapsed();
    assert!(
        took <= Duration::from_secs(4),
        "page 20 recovered in {took:?}"
    );
    assert!(
        took >= Duration::from_millis(900),
        "recovered in {took:?}: no stall"
    );
    assert!(held(&app) <= 400, "{} rows held", held(&app));

    let requests = requests(&server, GENERAL);
    assert_eq!(
        requests[3..],
        [
            vec![RESIDENT, page(20)],
            vec![RESIDENT],
            vec![RESIDENT, page(20)]
        ],
        "the return, then the recovery's narrowed and full requests: {requests:?}"
    );
}

/// `member_list_offline` (1,500 members, 900 offline): "Offline" is the last group, with its
/// full count, and scrolls like the rest; its rows are offline members.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn the_offline_scenario_scrolls_into_offline() {
    let server = DevServer::spawn(&fixtures(), "member_list_offline");
    let mut rig = Rig::start(&server).await;
    let app = rig.open(GENERAL).await;
    let list = community(&app, &rig.list);
    let last = list.headers.last().expect("groups");
    assert_eq!((last.label.as_str(), last.count), ("Offline", 900));
    let total = list.metrics(rig.list.expansion()).total_rows();
    let offline_header = total - 901;

    rig.scroll_to_row(offline_header - 2);
    let app = rig.until_shown("the start of Offline", LIMIT).await;
    let list = community(&app, &rig.list);
    let Some(RowModel::Header(header)) = list.row(offline_header) else {
        panic!("Offline's header: {:?}", list.row(offline_header));
    };
    assert_eq!(list.headers[*header].label, "Offline");

    rig.scroll(f32::MAX);
    let app = rig.until_shown("the end of Offline", LIMIT).await;
    let list = community(&app, &rig.list);
    let (first, last) = visible(&list, &rig.list);
    assert_eq!(last, total - 1);
    let rows: Vec<_> = list
        .members()
        .filter(|(row, _)| (first..=last).contains(row))
        .collect();
    assert!(rows.len() >= 15, "{} rows", rows.len());
    assert!(
        rows.iter()
            .all(|(_, member)| member.status == UserStatus::Offline),
        "the last rows are offline members"
    );
    let requests = requests(&server, GENERAL);
    assert!(
        requests.iter().all(|ranges| well_formed(ranges)),
        "{requests:?}"
    );
}

/// Another channel of the community and back, at the kept offset (D7): each list fills its
/// rows, and the first one's rows show again within 2 s.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn another_channel_and_back_keeps_the_list_usable() {
    let server = DevServer::spawn(&fixtures(), "member_list_large");
    let mut rig = Rig::start(&server).await;
    rig.open(GENERAL).await;
    rig.scroll_to_row(1_540);
    rig.until_shown("row 1,540", LIMIT).await;
    let offset = rig.list.viewport().offset_y;

    rig.act(UserAction::SelectChannel(STAFF)).await;
    rig.until("staff's rows at the kept offset", LIMIT, |app, state| {
        list_of(app, STAFF).is_some() && shows_members(app, state)
    })
    .await;
    assert_eq!(rig.list.viewport().offset_y, offset);
    assert!(
        requests(&server, STAFF).contains(&vec![RESIDENT, page(15)]),
        "{:?}",
        requests(&server, STAFF)
    );

    rig.act(UserAction::SelectChannel(GENERAL)).await;
    let back = Instant::now();
    let app = rig
        .until("general's rows again", LIMIT, |app, state| {
            app.ui.selected_channel == Some(GENERAL)
                && list_of(app, GENERAL).is_some()
                && shows_members(app, state)
        })
        .await;
    let took = back.elapsed();
    assert!(took <= Duration::from_secs(2), "general's rows in {took:?}");
    assert!(held(&app) <= 400, "{} rows held", held(&app));
    let general = requests(&server, GENERAL);
    assert_eq!(
        general.last(),
        Some(&vec![RESIDENT, page(15)]),
        "{general:?}"
    );
}

/// Nothing the client logs while a large list is opened and scrolled through names a
/// generated member: no display name, username or user id.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn the_log_names_no_member() {
    let server = DevServer::spawn(&fixtures(), "member_list_large");
    let mut rig = Rig::start(&server).await;
    rig.open(GENERAL).await;
    for row in [1_000, DEEP_ROW, LARGE_ROWS - 1, 0] {
        rig.scroll_to_row(row);
        rig.until_shown(&format!("row {row}"), LIMIT).await;
    }
    let text = log_text();
    assert!(
        text.contains("flaxative_core::"),
        "the client's log was not captured"
    );
    assert_eq!(generated_member_in(&text), None);
}
