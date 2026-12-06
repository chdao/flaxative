//! Daily use acceptance (Daily use plan, Task 41): one session of the whole client, end to
//! end, on the in-process `DevServer` playing `fixtures/scenarios/dailyuse.toml`, driven only
//! with what the views send — the `UserAction`s of the rows of the core's menus and models
//! (`menus::*`, `status_popout`, `friends_page`, `invites::cards`, `switcher`, the report
//! modal) and of `flaxative-ui`'s participant menu — and checked on the published snapshots
//! (what the views render), on the requests the client sent (`--record`'s `rest.jsonl`), on
//! the dispatches the devserver answered with (`gateway.jsonl`), on the op 3s the devserver
//! received, and on the fakes standing in for the desktop (notifications).
//!
//! restart keeps a draft, a recent search and the last channel of a guild → right-click
//! `#general`, "Mute channel ▸ For 15 minutes" (the whole override map on the wire and back
//! from the server) → no notification for a message there, a mention still badges → Do not
//! disturb for 1 hour (PATCH + op 3) → a custom status → accept hedy's request and block
//! mallory again (her messages collapse) → join "Lounge" through an invite card → create a
//! community → leave "Lounge" → Ctrl+K to `#general`, Alt+↓ twice, Escape marks it read →
//! join the full "Small room" (refusal modal) → community-mute grace from the participant
//! menu (PATCH) → mark linus's mention unread (`mention_count`), and again on an instance
//! without bulk acks (`legacy_ack = true`, the older `ack-bulk` route) → report a message (its steps) → "Big" sends
//! `PASSIVE_UPDATES` (unread dot).
//!
//! What this cannot cover (an Electron client on the same account, the live instance, a real
//! notification daemon, real idle time) is Charles's live checklist,
//! `docs/acceptance/dailyuse.md`.

#![cfg(feature = "devserver")]

use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex};
use std::time::{Duration, SystemTime, UNIX_EPOCH};

use flaxative::desktop_rt::{Desktop, TextClipboard, WindowControl};
use flaxative::{AppSnapshot, Config, Handle, Runtime};
use flaxative_core::chat::{Confirm, EmojiRef, FileRef, FileSource, SearchAction};
use flaxative_core::menus::{MenuItemKind, MenuModel, UserMenuContext};
use flaxative_core::report::{ReportBody, report_modal};
use flaxative_core::selectors::messages::{MessageListItem, message_list};
use flaxative_core::switcher::{SwitcherRowKind, switcher};
use flaxative_core::voice::{RefusalKind, voice_refusal};
use flaxative_core::{
    AddGuildAction, AddGuildStep, App, Auth, CoreEvent, CustomStatusDraft, Dir, FriendAction,
    FriendSurface, FriendsTab, InviteAction, NavAction, Notification, ReportAction, StatusDuration,
    SwitcherAction, UserAction, WindowCommand, invites, menus, notif_settings, presence,
    read_state, social,
};
use flaxative_platform::{NotificationIcon, Notifier, OnClick, Paths};
use flaxative_ui::screens::main::participant_menu;
use fluxer_devserver::ChatStep;
use fluxer_proto::models::RelationshipType;
use fluxer_proto::{Snowflake, Timestamp, UserStatus};
use serde_json::Value;
use tokio::sync::mpsc;

const ME: Snowflake = Snowflake(1_554_240_000_000_000_001);
const ADA: Snowflake = Snowflake(1_554_240_000_000_000_002);
const GRACE: Snowflake = Snowflake(1_554_240_000_000_000_004);
const HEDY: Snowflake = Snowflake(1_554_240_000_000_000_005);
const MALLORY: Snowflake = Snowflake(1_554_240_000_000_000_006);
/// "Forked", where the user moderates voice.
const FORKED: Snowflake = Snowflake(1_554_245_914_976_059_392);
const GENERAL: Snowflake = Snowflake(1_554_245_923_565_993_984);
const ANNOUNCEMENTS: Snowflake = Snowflake(1_554_245_923_565_993_987);
/// Muted in READY; two channels down from `#general` in the guild walk.
const RELEASES: Snowflake = Snowflake(1_554_245_923_565_993_990);
/// "Small room": `user_limit = 2`, grace and linus in it.
const SMALL_ROOM: Snowflake = Snowflake(1_554_245_923_565_993_997);
/// "Lounge", which the invite `lounge` joins, and its #welcome.
const LOUNGE: Snowflake = Snowflake(1_554_245_914_976_059_410);
const LOUNGE_WELCOME: Snowflake = Snowflake(1_554_245_923_565_994_010);
/// "Big", 300 members, never selected.
const BIG: Snowflake = Snowflake(1_554_245_914_976_059_400);
/// linus: "@charlie can you look at the release notes …".
const LINUS_MENTION: Snowflake = Snowflake(1_554_264_847_833_628_672);
/// grace: "Welcome back everyone, the release went out fine."
const GRACE_MESSAGE: Snowflake = Snowflake(1_554_265_351_150_108_672);
/// The overrides of Forked's READY row, which every write must carry along.
const READY_OVERRIDES: [&str; 4] = [
    "1554245923565993990",
    "1554245919271026689",
    "1554245919271026690",
    "1554245923565993992",
];
const STEP: Duration = Duration::from_secs(30);
/// How long a notification that must not come is waited for.
const QUIET: Duration = Duration::from_millis(1500);

/// What the fakes saw.
#[derive(Default)]
struct Fakes {
    shown: Mutex<Vec<Notification>>,
    window: Mutex<Vec<WindowCommand>>,
    text: Mutex<Vec<String>>,
}

struct FakeNotifier(Arc<Fakes>);

impl Notifier for FakeNotifier {
    fn notify(&self, notification: &Notification) -> flaxative_platform::notify::Result<()> {
        self.notify_with_icon(notification, None)
    }

    fn notify_with_icon(
        &self,
        notification: &Notification,
        _icon: Option<&NotificationIcon>,
    ) -> flaxative_platform::notify::Result<()> {
        self.0.shown.lock().unwrap().push(notification.clone());
        Ok(())
    }
}

struct FakeDesktop(Arc<Fakes>);

impl WindowControl for FakeDesktop {
    fn command(&self, command: WindowCommand) {
        self.0.window.lock().unwrap().push(command);
    }
}

impl TextClipboard for FakeDesktop {
    fn write_text(&self, text: String) {
        self.0.text.lock().unwrap().push(text);
    }
}

struct Rig {
    events: mpsc::Sender<CoreEvent>,
    handle: Handle,
    fakes: Arc<Fakes>,
    record_dir: PathBuf,
}

impl Rig {
    /// A client whose home (settings, token) is `home`, recording into `record_dir`.
    fn start(scenario: &str, home: &Path, record_dir: PathBuf) -> Self {
        let fakes = Arc::new(Fakes::default());
        let desktop = Desktop::new()
            .with_window(Arc::new(FakeDesktop(Arc::clone(&fakes))))
            .with_text_clipboard(Arc::new(FakeDesktop(Arc::clone(&fakes))));
        let notifier_fakes = Arc::clone(&fakes);
        let config = Config {
            devserver: Some(scenario.to_owned()),
            record: Some(record_dir.clone()),
            ..Config::default()
        };
        let (events, _applied, handle) = Runtime::new(config, Paths::under(home))
            .with_devserver_settings()
            .with_desktop(desktop)
            .with_notifier(move |_on_click: OnClick| Box::new(FakeNotifier(notifier_fakes)))
            .start();
        Self {
            events,
            handle,
            fakes,
            record_dir,
        }
    }

    async fn act(&self, action: UserAction) {
        self.events
            .send(CoreEvent::User(action))
            .await
            .expect("the runtime is running");
    }

    async fn wait_for(&self, what: &str, condition: impl Fn(&App) -> bool) -> AppSnapshot {
        self.wait_long(what, STEP, condition).await
    }

    async fn wait_long(
        &self,
        what: &str,
        limit: Duration,
        condition: impl Fn(&App) -> bool,
    ) -> AppSnapshot {
        let mut snapshots = self.handle.snapshots();
        let snapshot = tokio::time::timeout(limit, snapshots.wait_for(|app| condition(app)))
            .await
            .unwrap_or_else(|_| panic!("timed out waiting for: {what}"))
            .unwrap_or_else(|_| panic!("the runtime stopped while waiting for: {what}"));
        AppSnapshot::clone(&snapshot)
    }

    async fn logged_in(&self) -> AppSnapshot {
        self.wait_for("login and READY", |app| {
            matches!(app.session.auth, Auth::LoggedIn { .. })
                && app.guilds.by_id.contains_key(&FORKED)
        })
        .await
    }

    /// Clicks `channel`'s guild in the rail when another one is shown, then the channel in
    /// the sidebar, and waits for its messages.
    async fn open_channel(&self, channel: Snowflake) -> AppSnapshot {
        let guild = self
            .handle
            .snapshot()
            .channels
            .by_id
            .get(&channel)
            .and_then(|channel| channel.guild_id);
        if self.handle.snapshot().ui.selected_guild != guild {
            self.act(UserAction::SelectGuild(guild)).await;
            self.wait_for("the guild shown", |app| app.ui.selected_guild == guild)
                .await;
        }
        self.act(UserAction::SelectChannel(channel)).await;
        self.wait_for("the channel open with its messages", |app| {
            app.ui.selected_channel == Some(channel)
                && app
                    .messages
                    .by_channel
                    .get(&channel)
                    .is_some_and(|loaded| !loaded.items.is_empty())
        })
        .await
    }

    /// "Clicks" the row `path` of `menu` (submenu ids first): sends what the row sends.
    async fn click(&self, menu: &MenuModel, path: &[&str]) {
        let action = menu_action(menu, path)
            .unwrap_or_else(|| panic!("no row {path:?} in the menu: {}", menu_ids(menu)));
        self.act(action).await;
    }

    /// Accepts the open confirm the way its primary button does.
    async fn accept_confirm(&self, what: &str) {
        let app = self.wait_for(what, |app| app.chat.confirm.is_some()).await;
        let confirm = app.chat.confirm.clone().expect("a confirm");
        let accept = social::confirm_accept(&confirm, false).unwrap_or_else(|| match confirm {
            Confirm::LeaveGuild { guild_id } => UserAction::LeaveGuild {
                guild_id,
                confirmed: true,
            },
            other => panic!("no primary button for {other:?}"),
        });
        self.act(accept).await;
    }

    fn rest(&self) -> Vec<Value> {
        jsonl(&self.record_dir.join(flaxative::record::REST_FILE))
    }

    /// Waits for a recorded exchange of `method` whose path ends with `suffix` and that
    /// `matches`; returns the last such.
    async fn request(
        &self,
        what: &str,
        method: &str,
        suffix: &str,
        matches: impl Fn(&Value) -> bool,
    ) -> Value {
        let deadline = tokio::time::Instant::now() + STEP;
        loop {
            if let Some(found) = self
                .rest()
                .into_iter()
                .filter(|exchange| {
                    exchange["method"] == method
                        && exchange["path"]
                            .as_str()
                            .is_some_and(|path| path.ends_with(suffix))
                        && matches(exchange)
                })
                .last()
            {
                return found;
            }
            assert!(
                tokio::time::Instant::now() < deadline,
                "timed out waiting for the request: {what}"
            );
            tokio::time::sleep(Duration::from_millis(20)).await;
        }
    }

    /// The gateway dispatches received so far, by name, in order.
    fn dispatches(&self, name: &str) -> Vec<Value> {
        jsonl(&self.record_dir.join(flaxative::record::GATEWAY_FILE))
            .into_iter()
            .filter(|line| {
                line["dir"] == "recv" && line["frame"]["op"] == 0 && line["frame"]["t"] == name
            })
            .map(|line| line["frame"]["d"].clone())
            .collect()
    }

    async fn dispatch(&self, what: &str, name: &str, matches: impl Fn(&Value) -> bool) -> Value {
        let deadline = tokio::time::Instant::now() + STEP;
        loop {
            if let Some(found) = self.dispatches(name).into_iter().rfind(|d| matches(d)) {
                return found;
            }
            assert!(
                tokio::time::Instant::now() < deadline,
                "timed out waiting for the dispatch: {what}"
            );
            tokio::time::sleep(Duration::from_millis(20)).await;
        }
    }

    /// Waits for an op 3 with `status` at the devserver.
    async fn op3(&self, status: &str) -> Value {
        let deadline = tokio::time::Instant::now() + STEP;
        loop {
            if let Some(presence) = self.handle.devserver_presence()
                && let Some(op) = presence
                    .ops()
                    .into_iter()
                    .rfind(|op| op["status"] == status)
            {
                return op;
            }
            assert!(
                tokio::time::Instant::now() < deadline,
                "no op 3 with status {status}"
            );
            tokio::time::sleep(Duration::from_millis(20)).await;
        }
    }

    /// Plays a message of `user_id` in `channel_id`, as another member's client would.
    fn says(&self, channel_id: Snowflake, user_id: Snowflake, content: &str) {
        self.handle
            .chat_script()
            .expect("the devserver runs")
            .run(&ChatStep::Message {
                channel_id,
                user_id,
                content: content.to_owned(),
            })
            .expect("the step plays");
    }

    fn notifications(&self) -> Vec<Notification> {
        self.fakes.shown.lock().unwrap().clone()
    }

    async fn notification_in(&self, what: &str, channel: Snowflake) -> Notification {
        let deadline = tokio::time::Instant::now() + STEP;
        loop {
            if let Some(found) = self
                .notifications()
                .into_iter()
                .find(|notification| notification.channel_id == channel)
            {
                return found;
            }
            assert!(
                tokio::time::Instant::now() < deadline,
                "timed out waiting for the notification: {what}"
            );
            tokio::time::sleep(Duration::from_millis(20)).await;
        }
    }
}

/// What the row at `path` sends: an action row's action, a toggle's, a submenu row's
/// `on_press` when `path` ends on it.
fn menu_action(menu: &MenuModel, path: &[&str]) -> Option<UserAction> {
    let (first, rest) = path.split_first()?;
    let item = menu
        .groups
        .iter()
        .flatten()
        .find(|item| item.id.as_str() == *first)?;
    match (&item.kind, rest) {
        (MenuItemKind::Action(action) | MenuItemKind::Toggle { action, .. }, []) => {
            Some(action.clone())
        }
        (MenuItemKind::Submenu { on_press, .. }, []) => on_press.clone(),
        (MenuItemKind::Submenu { items, .. }, rest) => menu_action(
            &MenuModel {
                groups: vec![items.clone()],
            },
            rest,
        ),
        _ => None,
    }
}

fn menu_ids(menu: &MenuModel) -> String {
    menu.groups
        .iter()
        .flatten()
        .map(|item| item.id.as_str().to_owned())
        .collect::<Vec<_>>()
        .join(", ")
}

fn jsonl(path: &Path) -> Vec<Value> {
    let Ok(text) = std::fs::read_to_string(path) else {
        return Vec::new();
    };
    text.lines()
        .filter_map(|line| serde_json::from_str::<Value>(line).ok())
        .collect()
}

/// A snowflake as the server writes it, a string.
fn id_of(value: &Value) -> Option<Snowflake> {
    value.as_str()?.parse().ok().map(Snowflake)
}

/// Forked's override of `channel` in a guild settings object.
fn override_of(settings: &Value, channel: Snowflake) -> &Value {
    &settings["channel_overrides"][channel.0.to_string()]
}

/// Asserts `settings` (a PATCH body or the server's row) carries every READY override along
/// with the new mute of `#general` for 15 minutes.
fn assert_full_override_map(settings: &Value, what: &str) {
    let overrides = settings["channel_overrides"]
        .as_object()
        .unwrap_or_else(|| panic!("{what}: no channel_overrides in {settings}"));
    for key in READY_OVERRIDES {
        assert!(
            overrides.contains_key(key),
            "{what}: the override {key} of READY is missing: {settings}"
        );
    }
    // #releases stays muted, the Archive collapsed, #gallery on "Only mentions".
    assert_eq!(overrides["1554245923565993990"]["muted"], true, "{what}");
    assert_eq!(
        overrides["1554245919271026690"]["collapsed"], true,
        "{what}"
    );
    assert_eq!(
        overrides["1554245923565993992"]["message_notifications"], 1,
        "{what}"
    );
    let general = override_of(settings, GENERAL);
    assert_eq!(general["muted"], true, "{what}: {general}");
    // Milliseconds, as the original client sends (spec §3.4, §17 Q10).
    assert_eq!(
        general["mute_config"]["selected_time_window"], 900_000,
        "{what}: {general}"
    );
    assert!(
        general["mute_config"]["end_time"].is_string(),
        "{what}: {general}"
    );
}

/// The rows of the message list of `channel` that are blocked groups: `(first, count)`.
fn blocked_groups(app: &App, channel: Snowflake) -> Vec<(Snowflake, usize)> {
    message_list(app, channel)
        .into_iter()
        .filter_map(|item| match item {
            MessageListItem::BlockedGroup {
                first_id, count, ..
            } => Some((first_id, count)),
            _ => None,
        })
        .collect()
}

/// Whether a message of `user` is drawn as a message (not folded into a blocked group).
fn shows_messages_of(app: &App, channel: Snowflake, user: Snowflake) -> bool {
    message_list(app, channel).into_iter().any(|item| {
        matches!(item, MessageListItem::Message { record, .. } if record.message.author.id == user)
    })
}

/// Restart: a draft, a recent search and the last channel of a guild survive it.
async fn first_session(home: &Path, record: PathBuf) {
    let rig = Rig::start("dailyuse", home, record);
    rig.logged_in().await;

    rig.open_channel(GENERAL).await;
    let draft = "half a thought about the release";
    rig.act(UserAction::ComposerEdited {
        channel_id: GENERAL,
        text: draft.to_owned(),
        cursor: draft.len(),
    })
    .await;
    rig.act(UserAction::Search(SearchAction::Edit(
        "release notes".to_owned(),
    )))
    .await;
    rig.act(UserAction::Search(SearchAction::Submit)).await;
    rig.act(UserAction::Search(SearchAction::Close)).await;
    // The last channel of Forked becomes #announcements; then the DM list.
    rig.open_channel(ANNOUNCEMENTS).await;
    rig.act(UserAction::SelectGuild(None)).await;
    rig.wait_for("written to settings.toml", |app| {
        app.local_settings().as_ref().is_some_and(|settings| {
            settings.chat.drafts.get(&GENERAL).map(String::as_str) == Some(draft)
                && settings
                    .chat
                    .recent_searches
                    .values()
                    .flatten()
                    .any(|entry| entry.query == "release notes")
                && settings.navigation.selected_channels.get(&Some(FORKED)) == Some(&ANNOUNCEMENTS)
        })
    })
    .await;
    rig.handle.shutdown().await;
}

#[tokio::test(flavor = "multi_thread")]
async fn daily_use_session() {
    let dir = tempfile::tempdir().expect("temp dir");
    let home = dir.path().join("home");
    first_session(&home, dir.path().join("record-1")).await;

    // ---- the restart ------------------------------------------------------------------
    let rig = Rig::start("dailyuse", &home, dir.path().join("record-2"));
    let app = rig.logged_in().await;
    // Big starts read: what turns it unread at the end is its PASSIVE_UPDATES.
    assert!(!read_state::guild_has_unread(&app, BIG), "Big starts read");
    assert_eq!(
        app.chat
            .composer
            .by_channel
            .get(&GENERAL)
            .map(|draft| draft.text.as_str()),
        Some("half a thought about the release"),
        "the draft of #general survived the restart"
    );
    assert!(
        app.chat
            .search
            .recent
            .values()
            .flatten()
            .any(|entry| entry.query == "release notes"),
        "the recent search survived the restart"
    );
    rig.act(UserAction::SelectGuild(Some(FORKED))).await;
    rig.wait_for("Forked opens on its last channel", |app| {
        app.ui.selected_guild == Some(FORKED) && app.ui.selected_channel == Some(ANNOUNCEMENTS)
    })
    .await;

    // ---- mute #general for 15 minutes from its menu ----------------------------------
    let app = rig.open_channel(GENERAL).await;
    assert!(!notif_settings::is_muted(&app, GENERAL));
    rig.click(&menus::channel(&app, GENERAL), &["mute", "mute-15m"])
        .await;
    let patch = rig
        .request(
            "the guild settings PATCH",
            "PATCH",
            &format!("/users/@me/guilds/{}/settings", FORKED.0),
            |_| true,
        )
        .await;
    assert_full_override_map(&patch["request"], "the PATCH body");
    let echoed = rig
        .dispatch(
            "USER_GUILD_SETTINGS_UPDATE of Forked",
            "USER_GUILD_SETTINGS_UPDATE",
            |d| id_of(&d["guild_id"]) == Some(FORKED),
        )
        .await;
    assert_full_override_map(&echoed, "the devserver's settings");
    let app = rig
        .wait_for("#general muted", |app| {
            notif_settings::is_muted(app, GENERAL)
        })
        .await;
    // Its menu now offers "Unmute channel", with when the mute ends.
    let unmute = menus::channel(&app, GENERAL);
    let row = unmute
        .groups
        .iter()
        .flatten()
        .find(|item| item.id.as_str() == "unmute")
        .expect("an Unmute row");
    assert_eq!(row.label, "Unmute channel");
    assert!(
        row.hint
            .as_deref()
            .is_some_and(|hint| hint.starts_with("Muted until")),
        "{row:?}"
    );

    // ---- no notification from the muted channel; a mention still badges ------------
    rig.act(UserAction::SelectGuild(None)).await;
    rig.wait_for("the DM list", |app| app.ui.selected_guild.is_none())
        .await;
    let before = read_state::mention_count(&rig.handle.snapshot(), GENERAL);
    rig.says(GENERAL, ADA, "lunch anyone?");
    rig.says(
        GENERAL,
        ADA,
        "<@1554240000000000001> did you see the build?",
    );
    rig.wait_for("the mention badges #general", |app| {
        read_state::mention_count(app, GENERAL) > before
    })
    .await;
    // A message elsewhere does notify: the notifier works, the mute is what kept quiet.
    rig.says(ANNOUNCEMENTS, ADA, "the release notes are up");
    rig.notification_in("the message in #announcements", ANNOUNCEMENTS)
        .await;
    // By now both messages in #general are long applied: the mention counted once, the plain
    // message not at all.
    assert_eq!(
        read_state::mention_count(&rig.handle.snapshot(), GENERAL),
        before + 1
    );
    assert!(
        rig.notifications()
            .iter()
            .all(|notification| notification.channel_id != GENERAL),
        "a notification came from the muted #general: {:?}",
        rig.notifications()
    );

    // ---- Do not disturb for 1 hour ---------------------------------------------------
    let popout = presence::status_popout(&rig.handle.snapshot());
    let dnd = popout
        .rows
        .iter()
        .find(|row| row.status == UserStatus::Dnd)
        .expect("a Do not disturb row");
    assert_eq!(dnd.label, "Do not disturb");
    let one_hour = dnd
        .expiry
        .iter()
        .find(|option| option.duration == Some(StatusDuration::Hours(1)))
        .expect("For 1 hour");
    rig.act(one_hour.action.clone()).await;
    let patch = rig
        .request(
            "the status PATCH",
            "PATCH",
            "/users/@me/settings",
            |exchange| exchange["request"]["status"] == "dnd",
        )
        .await;
    assert!(
        patch["request"].get("custom_status").is_none(),
        "a status PATCH carries only its fields: {}",
        patch["request"]
    );
    // For one hour, then back to online.
    assert_eq!(
        patch["request"]["status_resets_to"], "online",
        "{}",
        patch["request"]
    );
    let resets_at: Timestamp = serde_json::from_value(patch["request"]["status_resets_at"].clone())
        .unwrap_or_else(|error| panic!("{error}: {}", patch["request"]));
    let now_ms = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map_or(0, |since| {
            i64::try_from(since.as_millis()).unwrap_or(i64::MAX)
        });
    let ahead = resets_at.unix_millis() - now_ms;
    assert!(
        (3_540_000..=3_600_000).contains(&ahead),
        "status_resets_at is {ahead} ms ahead, not about one hour"
    );
    rig.op3("dnd").await;
    rig.wait_for("Do not disturb", |app| {
        presence::own_status(app) == Some(UserStatus::Dnd)
    })
    .await;
    // DND silences every desktop notification.
    let shown = rig.notifications().len();
    rig.says(ANNOUNCEMENTS, ADA, "<@1554240000000000001> ping while busy");
    tokio::time::sleep(QUIET).await;
    assert_eq!(rig.notifications().len(), shown, "a notification in DND");

    // ---- a custom status -------------------------------------------------------------
    rig.act(UserAction::SetCustomStatus(Some(CustomStatusDraft {
        text: "Shipping daily use".to_owned(),
        emoji: Some(EmojiRef::Unicode("🚀".to_owned())),
        clear_after: Some(StatusDuration::Minutes(30)),
    })))
    .await;
    let patch = rig
        .request(
            "the custom status PATCH",
            "PATCH",
            "/users/@me/settings",
            |exchange| !exchange["request"]["custom_status"].is_null(),
        )
        .await;
    let custom = &patch["request"]["custom_status"];
    assert_eq!(custom["text"], "Shipping daily use", "{custom}");
    assert_eq!(custom["emoji_name"], "🚀", "{custom}");
    assert!(custom["expires_at"].is_string(), "{custom}");
    assert!(
        patch["request"].get("status").is_none(),
        "{}",
        patch["request"]
    );
    rig.wait_for("the custom status shown", |app| {
        presence::status_popout(app)
            .custom_status
            .is_some_and(|status| status.text.as_deref() == Some("Shipping daily use"))
    })
    .await;

    // ---- accept hedy's request from the friends page ---------------------------------
    rig.act(UserAction::SelectGuild(None)).await;
    rig.act(UserAction::OpenFriends(FriendsTab::Pending)).await;
    let app = rig
        .wait_for("the Pending tab", |app| {
            social::friends_page(app).tab == FriendsTab::Pending
        })
        .await;
    let page = social::friends_page(&app);
    assert_eq!(page.pending_badge, Some(1), "hedy's request badges the tab");
    let row = page
        .sections
        .iter()
        .flat_map(|section| &section.rows)
        .find(|row| row.user == HEDY)
        .expect("hedy's row on the Pending tab");
    let accept = row
        .buttons
        .iter()
        .find(|button| button.label == "Accept")
        .unwrap_or_else(|| panic!("an Accept button: {:?}", row.buttons));
    assert_eq!(accept.surface, FriendSurface::FriendsRow);
    rig.act(UserAction::Friend {
        action: FriendAction::Accept(HEDY),
        surface: FriendSurface::FriendsRow,
        confirmed: false,
    })
    .await;
    rig.accept_confirm("the accept confirm").await;
    rig.request(
        "the accept PUT",
        "PUT",
        &format!("/users/@me/relationships/{}", HEDY.0),
        |_| true,
    )
    .await;
    rig.wait_for("hedy is a friend", |app| {
        social::relationship(app, HEDY)
            .is_some_and(|relationship| relationship.r#type == RelationshipType::Friend)
    })
    .await;

    // ---- block mallory (unblocked first from Blocked users, then from her menu) ------
    let app = rig.open_channel(GENERAL).await;
    assert!(
        !blocked_groups(&app, GENERAL).is_empty(),
        "mallory, blocked in READY, is folded"
    );
    rig.act(UserAction::Friend {
        action: FriendAction::Unblock(MALLORY),
        surface: FriendSurface::BlockedList,
        confirmed: false,
    })
    .await;
    rig.accept_confirm("the unblock confirm").await;
    rig.wait_for("mallory's messages shown", |app| {
        shows_messages_of(app, GENERAL, MALLORY) && blocked_groups(app, GENERAL).is_empty()
    })
    .await;
    let menu = menus::user(
        &rig.handle.snapshot(),
        UserMenuContext {
            user_id: MALLORY,
            guild_id: Some(FORKED),
            channel_id: Some(GENERAL),
            message: None,
        },
    );
    rig.click(&menu, &["block"]).await;
    rig.accept_confirm("the block confirm").await;
    let put = rig
        .request(
            "the block PUT",
            "PUT",
            &format!("/users/@me/relationships/{}", MALLORY.0),
            |exchange| exchange["request"]["type"] == 2,
        )
        .await;
    assert_eq!(put["status"], 200, "{put}");
    assert_eq!(
        put["response"]["type"], 2,
        "the server's relationship: blocked"
    );
    let app = rig
        .wait_for("mallory's messages folded", |app| {
            !shows_messages_of(app, GENERAL, MALLORY)
        })
        .await;
    let groups = blocked_groups(&app, GENERAL);
    let mallorys = app.messages.by_channel[&GENERAL]
        .items
        .values()
        .filter(|record| record.message.author.id == MALLORY)
        .count();
    assert!(
        mallorys >= 3,
        "her three messages of `dailyuse/history.json`"
    );
    assert_eq!(
        groups.iter().map(|(_, count)| count).sum::<usize>(),
        mallorys,
        "every message of mallory's in a blocked group: {groups:?}"
    );
    // "hey, anyone around?" and "@charlie answer me" are one group: "2 blocked messages".
    assert!(
        groups.contains(&(Snowflake(1_554_264_344_517_148_672), 2)),
        "{groups:?}"
    );

    // ---- join "Lounge" through an invite card ----------------------------------------
    // An invite link on this server (the history's are rewritten the same way).
    let instance = rig.handle.snapshot().session.instance.clone();
    rig.says(
        GENERAL,
        ADA,
        &format!("Come hang out: {instance}invite/lounge"),
    );
    let app = rig
        .wait_for("ada's invite in #general", |app| {
            app.messages
                .by_channel
                .get(&GENERAL)
                .is_some_and(|channel| {
                    channel
                        .items
                        .values()
                        .any(|record| record.message.content.ends_with("/invite/lounge"))
                })
        })
        .await;
    let message = app.messages.by_channel[&GENERAL]
        .items
        .values()
        .rfind(|record| record.message.content.ends_with("/invite/lounge"))
        .expect("the invite message")
        .message
        .id;
    let cards = invites::cards(&app, GENERAL, message);
    assert_eq!(cards.len(), 1, "{cards:?}");
    rig.act(UserAction::Invite(InviteAction::Resolve(
        cards[0].code.clone(),
    )))
    .await;
    let app = rig
        .wait_for("the card resolved", |app| {
            matches!(
                invites::cards(app, GENERAL, message)
                    .first()
                    .map(|card| &card.card),
                Some(invites::InviteCard::Guild(_))
            )
        })
        .await;
    let invites::InviteCard::Guild(card) = invites::cards(&app, GENERAL, message)[0].card.clone()
    else {
        unreachable!()
    };
    assert_eq!(card.name, "Lounge");
    assert_eq!(card.button.label, "Join community");
    assert!(card.button.enabled);
    rig.act(UserAction::Invite(InviteAction::Accept(
        "lounge".to_owned(),
    )))
    .await;
    rig.wait_for("Lounge joined and #welcome open", |app| {
        app.guilds.by_id.contains_key(&LOUNGE)
            && app.ui.selected_guild == Some(LOUNGE)
            && app.ui.selected_channel == Some(LOUNGE_WELCOME)
    })
    .await;

    // ---- create a community ---------------------------------------------------------
    let icon = dir.path().join("icon.png");
    image::RgbaImage::from_pixel(64, 64, image::Rgba([40, 160, 90, 255]))
        .save(&icon)
        .expect("write the icon");
    let size = std::fs::metadata(&icon).expect("the icon").len();
    let guilds_before: Vec<Snowflake> =
        rig.handle.snapshot().guilds.by_id.keys().copied().collect();
    rig.act(UserAction::AddGuild(AddGuildAction::Open(
        AddGuildStep::Create,
    )))
    .await;
    rig.act(UserAction::AddGuild(AddGuildAction::SetName(
        "Acceptance club".to_owned(),
    )))
    .await;
    rig.act(UserAction::AddGuild(AddGuildAction::SetIcon(Some(
        FileRef {
            id: 1,
            source: FileSource::Path(icon),
            name: "icon.png".to_owned(),
            size,
            content_type: "image/png".to_owned(),
        },
    ))))
    .await;
    rig.act(UserAction::AddGuild(AddGuildAction::Create)).await;
    // `POST /guilds` with the icon as a data URI is not recorded (`dailyuse_rt.rs`): the
    // server's `GUILD_CREATE` shows what it got.
    let app = rig
        .wait_for("the new community selected", |app| {
            app.ui
                .selected_guild
                .is_some_and(|guild| !guilds_before.contains(&guild))
        })
        .await;
    let created = app.ui.selected_guild.expect("selected");
    assert_eq!(app.guilds.by_id[&created].guild.name, "Acceptance club");
    assert!(
        app.guilds.by_id[&created].guild.icon.is_some(),
        "the server took the icon"
    );
    let created_d = rig
        .dispatch("GUILD_CREATE of the new community", "GUILD_CREATE", |d| {
            id_of(&d["id"]) == Some(created)
        })
        .await;
    assert_eq!(
        created_d["properties"]["owner_id"],
        ME.0.to_string(),
        "{created_d}"
    );
    // Its owner cannot leave it (`CANNOT_LEAVE_GUILD_AS_OWNER`): no "Leave community".
    assert!(menu_action(&menus::guild(&app, created), &["leave-community"]).is_none());

    // ---- leave "Lounge" through its confirm ------------------------------------------
    rig.click(&menus::guild(&app, LOUNGE), &["leave-community"])
        .await;
    rig.accept_confirm("the leave confirm").await;
    rig.request(
        "DELETE /users/@me/guilds/{lounge}",
        "DELETE",
        &format!("/users/@me/guilds/{}", LOUNGE.0),
        |_| true,
    )
    .await;
    rig.wait_for("Lounge gone", |app| !app.guilds.by_id.contains_key(&LOUNGE))
        .await;

    // ---- Ctrl+K to #general, Alt+↓ twice, Escape --------------------------------------
    rig.act(UserAction::Switcher(SwitcherAction::Toggle)).await;
    rig.act(UserAction::Switcher(SwitcherAction::Edit(
        "general".to_owned(),
    )))
    .await;
    let app = rig
        .wait_for("the switcher lists #general", |app| {
            switcher(app).sections.iter().flat_map(|s| &s.rows).any(|row| {
                matches!(row.kind, SwitcherRowKind::TextChannel { channel_id, .. } if channel_id == GENERAL)
            })
        })
        .await;
    let model = switcher(&app);
    let first = model
        .sections
        .iter()
        .flat_map(|section| &section.rows)
        .next()
        .expect("a row");
    assert!(
        matches!(first.kind, SwitcherRowKind::TextChannel { channel_id, .. } if channel_id == GENERAL),
        "#general ranks first: {model:?}"
    );
    rig.act(UserAction::Switcher(SwitcherAction::Select(None)))
        .await;
    rig.wait_for("#general open", |app| {
        app.ui.selected_guild == Some(FORKED) && app.ui.selected_channel == Some(GENERAL)
    })
    .await;
    rig.act(UserAction::Navigate(NavAction::Channel(Dir::Next)))
        .await;
    rig.wait_for("#announcements", |app| {
        app.ui.selected_channel == Some(ANNOUNCEMENTS)
    })
    .await;
    rig.act(UserAction::Navigate(NavAction::Channel(Dir::Next)))
        .await;
    let app = rig
        .wait_for("#releases, muted, unread", |app| {
            app.ui.selected_channel == Some(RELEASES)
        })
        .await;
    // Muted channels are walked too; #releases is unread in READY (no read state).
    assert!(notif_settings::is_muted(&app, RELEASES));
    let unread_before = read_state::has_unread_messages(&app, RELEASES);
    rig.act(UserAction::Navigate(NavAction::MarkChannelRead))
        .await;
    rig.request("the ack of #releases", "POST", "/ack", |exchange| {
        exchange["path"]
            .as_str()
            .is_some_and(|path| path.contains(&format!("/channels/{}/", RELEASES.0)))
    })
    .await;
    rig.wait_for("#releases read", |app| {
        !read_state::has_unread_messages(app, RELEASES)
    })
    .await;
    assert!(unread_before, "Escape had something to mark read");

    // ---- join the full voice channel --------------------------------------------------
    rig.act(UserAction::JoinVoice {
        guild_id: Some(FORKED),
        channel_id: SMALL_ROOM,
    })
    .await;
    let app = rig
        .wait_for("the refusal modal", |app| voice_refusal(app).is_some())
        .await;
    let refusal = voice_refusal(&app).expect("shown");
    assert_eq!(refusal.kind, RefusalKind::Full);
    assert_eq!(refusal.title, "Voice channel full");
    rig.act(UserAction::DismissVoiceError).await;

    // ---- community-mute grace from the participant menu -------------------------------
    let app = rig.handle.snapshot();
    let model = participant_menu::model(&app, GRACE, None);
    assert!(
        model
            .groups
            .iter()
            .flatten()
            .any(|entry| *entry == participant_menu::Entry::CommunityMute(false)),
        "{:?}",
        model.labels()
    );
    // The row's message, `CommunityMute(true)`, sends this (`participant_menu::update`; its
    // `State` needs an iced `Point`, which this crate does not depend on).
    rig.act(UserAction::ServerMute {
        guild_id: FORKED,
        user_id: GRACE,
        muted: true,
    })
    .await;
    let patch = rig
        .request(
            "the member PATCH",
            "PATCH",
            &format!("/guilds/{}/members/{}", FORKED.0, GRACE.0),
            |_| true,
        )
        .await;
    assert_eq!(patch["request"], serde_json::json!({"mute": true}));
    rig.wait_for("grace community-muted", |app| {
        app.voice
            .states
            .of_user(GRACE)
            .next()
            .is_some_and(|state| state.mute)
    })
    .await;

    // ---- mark linus's mention unread --------------------------------------------------
    mark_mention_unread(&rig, false).await;

    // ---- report grace's message --------------------------------------------------------
    report_message(&rig).await;

    // ---- "Big" sends PASSIVE_UPDATES ----------------------------------------------------
    // One passive-sync tick now instead of the scenario's 30 s clock.
    let app = rig.handle.snapshot();
    assert_ne!(app.ui.selected_guild, Some(BIG));
    rig.handle
        .chat_script()
        .expect("the devserver runs")
        .passive_tick();
    rig.wait_for("Big turns unread", |app| {
        read_state::guild_has_unread(app, BIG)
    })
    .await;
    assert!(!rig.dispatches("PASSIVE_UPDATES").is_empty());
    // Nothing of the user's own went into a notification.
    assert!(rig.notifications().iter().all(|n| n.channel_id != BIG));
    rig.handle.shutdown().await;
}

/// "Mark as unread" on linus's mention: the ack goes to the message before it with the
/// mentions from there on, and the badge stays.
async fn mark_mention_unread(rig: &Rig, legacy: bool) {
    let app = rig.open_channel(GENERAL).await;
    let expected = read_state::manual_ack(&app, GENERAL, LINUS_MENTION).expect("an ack");
    assert!(expected.mention_count >= 1, "{expected:?}");
    rig.act(UserAction::MarkUnread {
        channel_id: GENERAL,
        message_id: LINUS_MENTION,
    })
    .await;
    // `POST /read-states/ack` with one manual entry (`ReadStates.ts:369-384`).
    let bulk = rig
        .request("the manual ack", "POST", "/read-states/ack", |exchange| {
            exchange["request"]["read_states"][0]["manual"] == true
        })
        .await;
    let entry = &bulk["request"]["read_states"][0];
    assert_eq!(entry["channel_id"], GENERAL.0.to_string(), "{bulk}");
    assert_eq!(
        entry["message_id"],
        expected.message_id.0.to_string(),
        "{bulk}"
    );
    assert_eq!(entry["mention_count"], expected.mention_count, "{bulk}");
    if legacy {
        // A 404 there: the per-message ack, with the same mentions.
        assert_eq!(bulk["status"], 404, "{bulk}");
        let ack = rig
            .request(
                "the per-message manual ack",
                "POST",
                &format!(
                    "/channels/{}/messages/{}/ack",
                    GENERAL.0, expected.message_id.0
                ),
                |_| true,
            )
            .await;
        assert_eq!(ack["request"]["manual"], true, "{ack}");
        assert_eq!(
            ack["request"]["mention_count"], expected.mention_count,
            "{ack}"
        );
    } else {
        assert!(
            bulk["status"].as_u64().is_some_and(|status| status < 300),
            "{bulk}"
        );
    }
    let app = rig
        .wait_for("#general unread with its mention", |app| {
            // Muted or not: in the session #general is muted for 15 minutes.
            read_state::has_unread_messages(app, GENERAL)
                && read_state::mention_count(app, GENERAL) == expected.mention_count
        })
        .await;
    assert!(read_state::mention_count(&app, GENERAL) >= 1);
}

/// "Report message" on grace's message through the flow's screens.
async fn report_message(rig: &Rig) {
    rig.open_channel(GENERAL).await;
    rig.act(UserAction::Report(ReportAction::Open {
        channel_id: GENERAL,
        message_id: GRACE_MESSAGE,
    }))
    .await;
    let app = rig
        .wait_for("the first screen", |app| {
            report_modal(app).is_some_and(|modal| matches!(modal.body, ReportBody::Screen { .. }))
        })
        .await;
    let modal = report_modal(&app).expect("open");
    let ReportBody::Screen { options, .. } = &modal.body else {
        unreachable!()
    };
    assert!(
        options
            .iter()
            .any(|option| option.label == "Sharing someone's private details"),
        "{options:?}"
    );
    rig.act(UserAction::Report(ReportAction::Choose(
        "private_info".to_owned(),
    )))
    .await;
    rig.wait_for("the checklist", |app| {
        report_modal(app).is_some_and(|modal| {
            matches!(
                modal.body,
                ReportBody::Screen {
                    checklist: Some(_),
                    ..
                }
            )
        })
    })
    .await;
    rig.act(UserAction::Report(ReportAction::ToggleItem(
        "email".to_owned(),
    )))
    .await;
    rig.act(UserAction::Report(ReportAction::Next)).await;
    let app = rig
        .wait_for("the summary", |app| {
            report_modal(app).is_some_and(|modal| matches!(modal.body, ReportBody::Summary { .. }))
        })
        .await;
    let ReportBody::Summary { answers, .. } = report_modal(&app).expect("open").body else {
        unreachable!()
    };
    assert!(
        answers
            .iter()
            .any(|answer| answer.contains("Email address")),
        "{answers:?}"
    );
    rig.act(UserAction::Report(ReportAction::Submit)).await;
    let submission = rig
        .request(
            "the report submission",
            "POST",
            "/reports/flows/message/submissions",
            |_| true,
        )
        .await;
    let body = &submission["request"];
    assert_eq!(body["message_id"], GRACE_MESSAGE.0.to_string(), "{body}");
    let text = body.to_string();
    for needle in ["root_message", "private_info", "email"] {
        assert!(text.contains(needle), "the steps carry {needle}: {body}");
    }
    assert!(
        !text.contains("Welcome back everyone"),
        "no message content is copied: {body}"
    );
    rig.wait_for("the thank-you screen", |app| {
        report_modal(app).is_some_and(|modal| matches!(modal.body, ReportBody::Thanks { .. }))
    })
    .await;
    rig.act(UserAction::Report(ReportAction::Close)).await;
}

/// "Mark as unread" once more on an instance without `POST /read-states/ack`.
#[tokio::test(flavor = "multi_thread")]
async fn mark_mention_unread_with_legacy_ack() {
    let dir = tempfile::tempdir().expect("temp dir");
    let rig = Rig::start(
        "dailyuse_legacy_ack",
        &dir.path().join("home"),
        dir.path().join("record"),
    );
    rig.logged_in().await;
    mark_mention_unread(&rig, true).await;
    // The bulk ack is a 404 here: "Mark as read" on the guild falls back to the older
    // `POST /read-states/ack-bulk`, every channel in one request (#623).
    rig.act(UserAction::MarkGuildRead(FORKED)).await;
    rig.request(
        "the legacy bulk ack with #general",
        "POST",
        "/read-states/ack-bulk",
        |exchange| {
            exchange["request"]["read_states"]
                .as_array()
                .is_some_and(|entries| {
                    entries.iter().any(|entry| {
                        entry["channel_id"]
                            .as_str()
                            .and_then(|id| id.parse::<u64>().ok())
                            == Some(GENERAL.0)
                    })
                })
        },
    )
    .await;
    rig.wait_for("#general read", |app| !read_state::unread(app, GENERAL))
        .await;
    rig.handle.shutdown().await;
}

/// Big's #chatter, its second channel (#lobby is its default).
const BIG_CHATTER: Snowflake = Snowflake(1_554_245_923_565_994_001);

/// The app starts where it was closed (#615): quit on a channel of the second community
/// (Big, after Forked in the rail), start again, and that channel is on screen without a
/// click, with its messages.
#[tokio::test(flavor = "multi_thread")]
async fn starts_on_the_channel_it_was_closed_on() {
    let dir = tempfile::tempdir().expect("temp dir");
    let home = dir.path().join("home");

    let rig = Rig::start("dailyuse", &home, dir.path().join("record-1"));
    rig.logged_in().await;
    rig.wait_for("Big in the store", |app| {
        app.guilds.by_id.contains_key(&BIG)
    })
    .await;
    rig.act(UserAction::OpenGuild(BIG)).await;
    rig.wait_for("Big shown", |app| app.ui.selected_guild == Some(BIG))
        .await;
    rig.open_channel(BIG_CHATTER).await;
    rig.wait_for("the place written to settings.toml", |app| {
        app.local_settings().as_ref().is_some_and(|settings| {
            settings.navigation.last_location
                == Some(flaxative_core::LastLocation {
                    guild_id: Some(BIG),
                    channel_id: Some(BIG_CHATTER),
                })
        })
    })
    .await;
    rig.handle.shutdown().await;

    let rig = Rig::start("dailyuse", &home, dir.path().join("record-2"));
    rig.wait_for("Big's #chatter on screen after the start", |app| {
        matches!(app.session.auth, Auth::LoggedIn { .. })
            && app.ui.selected_guild == Some(BIG)
            && app.ui.selected_channel == Some(BIG_CHATTER)
            && app
                .messages
                .by_channel
                .get(&BIG_CHATTER)
                .is_some_and(|loaded| !loaded.items.is_empty())
    })
    .await;
    rig.handle.shutdown().await;
}
