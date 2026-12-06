//! Server administration acceptance (Server administration plan, Task 35): the whole client,
//! end to end, on the in-process `DevServer` playing `fixtures/scenarios/serveradmin.toml`
//! (`serveradmin_acceptance.toml` adds two empty communities the user owns), driven only
//! with what the views send — the `UserAction`s of the core's menus (`menus::channel`,
//! `menus::user`) and of the settings screens, modals and confirms — and checked on the
//! published snapshots (what the views render), on the requests the devserver accepted
//! (their bodies and the sudo token each carried) and on the session's `--record` output.
//!
//! As the owner of "Forked":
//!
//! 1. `channels_as_owner`: "Edit channel" from the channel menu, name, topic and slowmode,
//!    saved (only the changed fields) → closing while dirty flashes and stays → an override
//!    for Helpers and VIEW_CHANNEL denied to @everyone, saved (the whole array) → "Sync with
//!    category" → #general dragged below #announcements and into "Quiet corner" (one-element
//!    bodies, the order kept after `CHANNEL_UPDATE_BULK`) → another client reorders (the
//!    sidebar follows) → duplicate and delete a channel.
//! 2. `roles_as_owner`: create, rename, colour, MANAGE_MESSAGES, dragged above Helpers, saved
//!    (the role PATCH, then the order) → duplicate → delete.
//! 3. `members_as_owner`: tick a role from the user menu → nickname, a 10-minute timeout with
//!    a reason, its removal, kick, a 1-day ban deleting 1 hour of messages (bodies asserted).
//! 4. `bans_and_invites_as_owner`: a ban's details, its revocation → an invite revoked,
//!    invites paused and enabled again.
//! 5. `overview_as_owner`: name, idle timeout, "Hide join messages", flexible names (the
//!    features differ by exactly one name).
//! 6. `members_page_as_owner`: the server indexing first, then search, role filter, page 2.
//! 7. `identity_check_as_owner`: transfer Forked with the scenario's password; delete
//!    "Throwaway" within 4.5 minutes without a second prompt; delete "Scratch" after the
//!    token's expiry, with a prompt and a wrong password first.
//! 8. `logout_drops_the_sudo_token`: a token held by the real runtime is gone after a
//!    logout, and the next session is asked again.
//!
//! As a moderator (`serveradmin_moderator`): `moderator_sees_the_hierarchy` — roles at or
//! above theirs locked, permission switches they lack disabled with the reason, no Overview,
//! Moderation or Invites tabs, no rows for a member above them, and a forced request answered
//! `MISSING_PERMISSIONS` that reverts with the original's text.
//!
//! Every test records its session (`--record`) and checks that it holds no password, code or
//! sudo token. The steps are split by area (one runtime each) so that each stays well within
//! the scenario's scripted "other client" timeline (90 s), which would otherwise move roles
//! under the test. What this cannot cover (an Electron client on the same account, the live
//! instance) is Charles's live checklist, `docs/acceptance/serveradmin.md`.

#![cfg(feature = "devserver")]

use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use flaxative::admin_rt::{Clock, SUDO_TOKEN_LIFETIME, SudoTokens};
use flaxative::record::{REDACTED, REST_FILE};
use flaxative::{AppSnapshot, Config, Handle, Runtime, VoiceBackend};
use flaxative_audio::NullHost;
use flaxative_core::admin::perm_spec::DisabledReason;
use flaxative_core::admin::{
    self, AdminAction, BanForm, BanListAction, ChannelAdminAction, ChannelMove, ChannelTab,
    FieldEdit, FormAction, GuildTab, InviteListAction, Loadable, MemberAction, MembersPageAction,
    ModerationModal, MoveTarget, OverwriteAction, OverwriteTarget, RoleAction, RoleEdit, RoleMove,
    RoleMoveTarget, SettingsTabRef, SudoAction, SudoAnswer, TriState,
};
use flaxative_core::chat::Confirm;
use flaxative_core::menus::{self, MenuItem, MenuItemId, MenuItemKind, MenuModel, UserMenuContext};
use flaxative_core::{App, Auth, CoreEvent, UserAction};
use flaxative_platform::Paths;
use flaxative_voice::FakeRoom;
use fluxer_devserver::{DEMO_LOGIN, DEMO_PASSWORD, MFA_CODE, RecordedRequest};
use fluxer_proto::models::guild_features;
use fluxer_proto::{Permissions, Snowflake, Timestamp};
use secrecy::SecretString;
use serde_json::{Value, json};
use tokio::sync::mpsc;

const ME: Snowflake = Snowflake(1_554_240_000_000_000_001);
const GRACE: Snowflake = Snowflake(1_554_240_000_000_000_004);
const MALLORY: Snowflake = Snowflake(1_554_240_000_000_000_006);
const LINUS: Snowflake = Snowflake(1_554_240_000_000_000_007);
/// Banned in `serveradmin/bans.json`.
const SPAMFARM: Snowflake = Snowflake(1_554_240_000_000_000_201);
const FORKED: Snowflake = Snowflake(1_554_245_914_976_059_392);
/// The two empty communities of `serveradmin_acceptance.toml`, owned by the user.
const THROWAWAY: Snowflake = Snowflake(1_554_245_914_976_059_420);
const SCRATCH: Snowflake = Snowflake(1_554_245_914_976_059_430);
const LOBBY: Snowflake = Snowflake(1_554_245_919_271_026_688);
const QUIET_CORNER: Snowflake = Snowflake(1_554_245_919_271_026_689);
const GENERAL: Snowflake = Snowflake(1_554_245_923_565_993_984);
const ANNOUNCEMENTS: Snowflake = Snowflake(1_554_245_923_565_993_987);
const OFF_TOPIC: Snowflake = Snowflake(1_554_245_923_565_993_995);
const ADMINS: Snowflake = Snowflake(1_554_245_932_155_928_570);
const MODERATORS: Snowflake = Snowflake(1_554_245_932_155_928_576);
const HELPERS: Snowflake = Snowflake(1_554_245_932_155_928_580);
const MEMBERS: Snowflake = Snowflake(1_554_245_932_155_928_590);
/// An invite of `serveradmin/invites.json`.
const INVITE: &str = "Hq7mPz2K";
/// A password that is not the scenario's.
const WRONG_PASSWORD: &str = "hunter2-not-the-password";
const STEP: Duration = Duration::from_secs(30);
/// The members page polls an indexing server every 5 s.
const INDEXING_STEP: Duration = Duration::from_secs(20);

// ---------------------------------------------------------------------------------------
// The rig

struct Rig {
    events: mpsc::Sender<CoreEvent>,
    handle: Handle,
    /// The runtime's sudo token holder, on a clock the test moves.
    tokens: SudoTokens,
    now: Arc<Mutex<Instant>>,
    record_dir: PathBuf,
    _dir: tempfile::TempDir,
}

impl Rig {
    fn start(scenario: &str) -> Rig {
        let dir = tempfile::tempdir().expect("temp dir");
        let record_dir = dir.path().join("record");
        let (room, _room_control) = FakeRoom::new();
        let (host, audio) = NullHost::new();
        let now = Arc::new(Mutex::new(Instant::now()));
        let clock: Clock = {
            let now = Arc::clone(&now);
            Arc::new(move || *now.lock().unwrap())
        };
        let tokens = SudoTokens::with_clock(clock);
        let config = Config {
            devserver: Some(scenario.to_owned()),
            record: Some(record_dir.clone()),
            ..Config::default()
        };
        let (events, _applied, handle) =
            Runtime::new(config, Paths::under(&dir.path().join("home")))
                .with_voice_backend(VoiceBackend::paced_null(room, host, audio))
                .with_sudo_tokens(tokens.clone())
                .start();
        Rig {
            events,
            handle,
            tokens,
            now,
            record_dir,
            _dir: dir,
        }
    }

    async fn wait_for(&self, what: &str, condition: impl Fn(&App) -> bool) -> AppSnapshot {
        let mut snapshots = self.handle.snapshots();
        let snapshot = tokio::time::timeout(STEP, snapshots.wait_for(|app| condition(app)))
            .await
            .unwrap_or_else(|_| panic!("timed out waiting for: {what}"))
            .unwrap_or_else(|_| panic!("the runtime stopped while waiting for: {what}"));
        AppSnapshot::clone(&snapshot)
    }

    fn app(&self) -> AppSnapshot {
        self.handle.snapshot()
    }

    async fn user(&self, action: UserAction) {
        self.events
            .send(CoreEvent::User(action))
            .await
            .expect("the runtime is running");
    }

    async fn send(&self, action: AdminAction) {
        self.user(UserAction::Admin(action)).await;
    }

    async fn logged_in(&self) -> AppSnapshot {
        self.wait_for("login and READY", |app| {
            matches!(app.session.auth, Auth::LoggedIn { .. })
                && app.guilds.by_id.contains_key(&FORKED)
        })
        .await
    }

    /// Every administration request the devserver accepted so far.
    fn recorded(&self) -> Vec<RecordedRequest> {
        self.handle
            .admin_script()
            .expect("the devserver runs")
            .recorded()
    }

    /// Waits until the devserver has accepted `count` requests more than `before` and
    /// returns the new ones.
    async fn new_requests(&self, what: &str, before: usize, count: usize) -> Vec<RecordedRequest> {
        let deadline = Instant::now() + STEP;
        loop {
            let all = self.recorded();
            if all.len() >= before + count {
                return all[before..].to_vec();
            }
            assert!(
                Instant::now() < deadline,
                "timed out waiting for {what}: {:?}",
                &all[before.min(all.len())..]
            );
            tokio::time::sleep(Duration::from_millis(25)).await;
        }
    }

    /// The new requests to `path` (suffix of `/api/v1`) since `before`.
    fn requests_to(&self, before: usize, method: &str, path: &str) -> Vec<RecordedRequest> {
        let path = format!("/api/v1{path}");
        self.recorded()[before..]
            .iter()
            .filter(|request| request.method == method && request.path == path)
            .cloned()
            .collect()
    }

    /// Opens Forked's `#general`, so that its member list (and with it the members the
    /// menus are for) reaches the store, as when the user right-clicks a member there.
    async fn show_members(&self, users: &[Snowflake]) -> AppSnapshot {
        self.user(UserAction::SelectGuild(Some(FORKED))).await;
        self.user(UserAction::SelectChannel(GENERAL)).await;
        self.wait_for("the members in the store", |app| {
            app.guilds
                .by_id
                .get(&FORKED)
                .is_some_and(|record| users.iter().all(|user| record.members.contains_key(user)))
        })
        .await
    }

    /// The REST exchanges of `--record` so far (`rest.jsonl`, written line by line) with
    /// `method` and `path` (after `/api/v1`), answered 2xx.
    fn sent(&self, method: &str, path: &str) -> Vec<Value> {
        let path = format!("/api/v1{path}");
        std::fs::read_to_string(self.record_dir.join(REST_FILE))
            .unwrap_or_default()
            .lines()
            .filter_map(|line| serde_json::from_str::<Value>(line).ok())
            .filter(|line| {
                line["method"] == method
                    && line["path"] == path.as_str()
                    && line["status"]
                        .as_u64()
                        .is_some_and(|s| (200..300).contains(&s))
            })
            .collect()
    }

    /// [`sent`](Self::sent) once `found` accepts it. The record is written after the answer
    /// has reached the store, so a request the store already shows may not be in it yet.
    async fn sent_when(
        &self,
        method: &str,
        path: &str,
        found: impl Fn(&[Value]) -> bool,
    ) -> Vec<Value> {
        let deadline = std::time::Instant::now() + std::time::Duration::from_secs(30);
        loop {
            let sent = self.sent(method, path);
            if found(&sent) {
                return sent;
            }
            assert!(
                std::time::Instant::now() < deadline,
                "{method} {path} is not in the record: {sent:?}"
            );
            tokio::time::sleep(std::time::Duration::from_millis(20)).await;
        }
    }

    async fn open_guild_settings(&self, guild_id: Snowflake, tab: GuildTab) {
        self.send(AdminAction::OpenGuildSettings {
            guild_id,
            tab: Some(tab),
        })
        .await;
        self.wait_for("community settings open", |app| {
            app.admin
                .guild_settings
                .as_ref()
                .is_some_and(|settings| settings.guild_id == guild_id && settings.tab == tab)
        })
        .await;
    }

    /// Waits until the runtime holds a sudo token: the answer that carries it can reach the
    /// runtime after the gateway event the store shows.
    async fn token_held(&self) {
        let deadline = Instant::now() + STEP;
        while !self.tokens.holds() {
            assert!(Instant::now() < deadline, "no sudo token held");
            tokio::time::sleep(Duration::from_millis(10)).await;
        }
    }

    async fn advance(&self, by: Duration) {
        *self.now.lock().unwrap() += by;
    }

    /// Stops the runtime and checks the recording: no password, code or sudo token, and
    /// every identity-check field that was sent is redacted.
    async fn finish(self) {
        let sent_tokens: Vec<String> = self
            .recorded()
            .into_iter()
            .filter_map(|request| request.sudo_token)
            .collect();
        self.handle.shutdown().await;
        assert_recording_is_clean(&self.record_dir, &sent_tokens);
    }
}

fn assert_recording_is_clean(record_dir: &Path, sent_tokens: &[String]) {
    let text = std::fs::read_to_string(record_dir.join(REST_FILE)).expect("the recording");
    assert!(
        !text.contains(WRONG_PASSWORD),
        "a typed password is in the recording"
    );
    assert!(
        !text.contains("devserver-sudo."),
        "a sudo token is in the recording"
    );
    for token in sent_tokens {
        assert!(
            !text.contains(token.as_str()),
            "a sent sudo token is recorded"
        );
    }
    for line in text.lines() {
        let line: Value = serde_json::from_str(line).expect("a JSON line");
        // The accepted password, under any field at any depth. It is also the demo account's
        // login ("demo"), so only a `login` field may hold that text.
        assert_no_password(&line, None);
        for side in ["request", "response"] {
            for field in ["password", "mfa_code"] {
                if let Some(value) = line[side].get(field) {
                    assert_eq!(value, REDACTED, "{field} recorded in a {side}");
                }
            }
        }
    }
}

/// Fails when a string of `value` (at any depth) is [`DEMO_PASSWORD`] or contains it as a
/// word, except the value of a `login` field (the demo login is the same text).
fn assert_no_password(value: &Value, key: Option<&str>) {
    match value {
        Value::String(text) => {
            let leaked = text
                .split(|c: char| !c.is_alphanumeric())
                .any(|word| word == DEMO_PASSWORD);
            assert!(
                !leaked || (key == Some("login") && text == DEMO_LOGIN),
                "the accepted password is in the recording, under {key:?}"
            );
        }
        Value::Array(items) => items.iter().for_each(|item| assert_no_password(item, key)),
        Value::Object(fields) => {
            for (name, field) in fields {
                assert_no_password(field, Some(name));
            }
        }
        _ => {}
    }
}

fn find<'a>(menu: &'a MenuModel, id: &MenuItemId) -> &'a MenuItem {
    menu.groups
        .iter()
        .flatten()
        .find(|item| item.id == *id)
        .unwrap_or_else(|| panic!("no row {}", id.as_str()))
}

fn action_of(item: &MenuItem) -> UserAction {
    match &item.kind {
        MenuItemKind::Action(action) | MenuItemKind::Toggle { action, .. } => action.clone(),
        other => panic!("{} is not an action row: {other:?}", item.id.as_str()),
    }
}

fn admin_ids(menu: &MenuModel) -> Vec<String> {
    menu.groups
        .iter()
        .flatten()
        .filter(|item| MenuItemId::ADMIN_ROWS.contains(&item.id))
        .map(|item| item.id.as_str().to_owned())
        .collect()
}

fn in_forked(user_id: Snowflake) -> UserMenuContext {
    UserMenuContext {
        user_id,
        guild_id: Some(FORKED),
        channel_id: None,
        message: None,
    }
}

fn member_roles(app: &App, user: Snowflake) -> Vec<Snowflake> {
    app.guilds
        .by_id
        .get(&FORKED)
        .and_then(|record| record.members.get(&user))
        .map(|member| member.roles.clone())
        .unwrap_or_default()
}

fn password(value: &str) -> SudoAnswer {
    SudoAnswer::Password(SecretString::from(value.to_owned()))
}

fn code(value: &str) -> SudoAnswer {
    SudoAnswer::Totp(SecretString::from(value.to_owned()))
}

fn id(value: &Value) -> Snowflake {
    Snowflake(
        value
            .as_str()
            .and_then(|text| text.parse().ok())
            .unwrap_or_else(|| panic!("not a snowflake: {value}")),
    )
}

// ---------------------------------------------------------------------------------------
// 1. Channels

#[tokio::test(flavor = "multi_thread")]
async fn channels_as_owner() {
    let rig = Rig::start("serveradmin");
    let app = rig.logged_in().await;
    let ready_overrides = app.channels.by_id[&GENERAL].permission_overwrites.clone();

    // "Edit channel" from the channel menu.
    let edit = action_of(find(
        &menus::channel(&app, GENERAL),
        &MenuItemId::EDIT_CHANNEL,
    ));
    rig.user(edit).await;
    rig.wait_for("channel settings of #general", |app| {
        app.admin
            .channel_settings
            .as_ref()
            .is_some_and(|s| s.channel_id == GENERAL && s.tab == ChannelTab::Overview)
    })
    .await;
    for edit in [
        FieldEdit::Name("board-games".to_owned()),
        FieldEdit::Topic("Dice and cards".to_owned()),
        FieldEdit::Slowmode(30),
    ] {
        rig.send(AdminAction::Form(FormAction::Edit(edit))).await;
    }
    let app = rig
        .wait_for("the overview dirty", |app| {
            app.admin
                .channel_settings
                .as_ref()
                .is_some_and(|s| s.overview.dirty())
        })
        .await;
    let flash = app.admin.channel_settings.as_ref().unwrap().flash;

    // Closing while dirty flashes the bar and stays.
    rig.send(AdminAction::CloseSettings).await;
    let app = rig
        .wait_for("the bar flashed", |app| {
            app.admin
                .channel_settings
                .as_ref()
                .is_some_and(|s| s.flash > flash)
        })
        .await;
    assert!(app.admin.channel_settings.is_some(), "the screen stays");

    let before = rig.recorded().len();
    rig.send(AdminAction::Form(FormAction::Save)).await;
    rig.wait_for("the new name in the store", |app| {
        app.channels.by_id[&GENERAL].name.as_deref() == Some("board-games")
            && app
                .admin
                .channel_settings
                .as_ref()
                .is_some_and(|s| !s.overview.dirty())
    })
    .await;
    let patch = rig.requests_to(before, "PATCH", &format!("/channels/{GENERAL}"));
    assert_eq!(patch.len(), 1);
    assert_eq!(
        patch[0].body,
        json!({"name": "board-games", "topic": "Dice and cards", "rate_limit_per_user": 30}),
        "only the changed fields"
    );

    // Permissions: an override for Helpers, VIEW_CHANNEL denied to @everyone.
    rig.send(AdminAction::SelectTab(SettingsTabRef::Channel(
        ChannelTab::Permissions,
    )))
    .await;
    rig.wait_for("the Permissions tab", |app| {
        app.admin
            .channel_settings
            .as_ref()
            .is_some_and(|s| s.tab == ChannelTab::Permissions)
    })
    .await;
    rig.send(AdminAction::Overwrite(OverwriteAction::Add(
        OverwriteTarget::Role(HELPERS),
    )))
    .await;
    rig.send(AdminAction::Overwrite(OverwriteAction::Set {
        permission: Permissions::SEND_MESSAGES,
        state: TriState::Allow,
    }))
    .await;
    rig.send(AdminAction::Overwrite(OverwriteAction::Select(
        OverwriteTarget::Role(FORKED),
    )))
    .await;
    rig.send(AdminAction::Overwrite(OverwriteAction::Set {
        permission: Permissions::VIEW_CHANNEL,
        state: TriState::Deny,
    }))
    .await;
    let app = rig
        .wait_for("the overrides dirty", |app| {
            app.admin.channel_settings.as_ref().is_some_and(|s| {
                s.overwrites
                    .draft
                    .iter()
                    .any(|ow| ow.id == FORKED && ow.deny.contains(Permissions::VIEW_CHANNEL))
            })
        })
        .await;
    let draft = app
        .admin
        .channel_settings
        .as_ref()
        .unwrap()
        .overwrites
        .draft
        .clone();
    let before = rig.recorded().len();
    rig.send(AdminAction::Form(FormAction::Save)).await;
    let app = rig
        .wait_for("the overrides saved", |app| {
            app.channels.by_id[&GENERAL]
                .permission_overwrites
                .iter()
                .any(|ow| ow.id == HELPERS)
                && app
                    .admin
                    .channel_settings
                    .as_ref()
                    .is_some_and(|s| !s.overwrites.dirty() && !s.overwrites.saving)
        })
        .await;
    let patch = rig.requests_to(before, "PATCH", &format!("/channels/{GENERAL}"));
    assert_eq!(patch.len(), 1);
    let sent = patch[0].body["permission_overwrites"]
        .as_array()
        .expect("the whole array")
        .clone();
    assert_eq!(
        patch[0].body.as_object().unwrap().len(),
        1,
        "only the overrides"
    );
    assert_eq!(
        sent,
        serde_json::to_value(&draft)
            .unwrap()
            .as_array()
            .unwrap()
            .clone()
    );
    for kept in &ready_overrides {
        assert!(
            sent.iter().any(|ow| id(&ow["id"]) == kept.id),
            "READY's override of {} carried along",
            kept.id
        );
    }
    let helpers = sent.iter().find(|ow| id(&ow["id"]) == HELPERS).unwrap();
    assert_eq!(
        helpers["allow"],
        Permissions::SEND_MESSAGES.bits().to_string()
    );
    let everyone = sent.iter().find(|ow| id(&ow["id"]) == FORKED).unwrap();
    assert_eq!(
        everyone["deny"],
        Permissions::VIEW_CHANNEL.bits().to_string()
    );
    assert_ne!(
        app.channels.by_id[&GENERAL].permission_overwrites,
        app.channels.by_id[&LOBBY].permission_overwrites
    );

    // "Sync with category": the category's overrides, saved at once.
    let before = rig.recorded().len();
    rig.send(AdminAction::Overwrite(OverwriteAction::SyncWithCategory))
        .await;
    let app = rig
        .wait_for("#general synced with Lobby", |app| {
            let general = &app.channels.by_id[&GENERAL].permission_overwrites;
            let lobby = &app.channels.by_id[&LOBBY].permission_overwrites;
            general.len() == lobby.len() && lobby.iter().all(|ow| general.contains(ow))
        })
        .await;
    let patch = rig.requests_to(before, "PATCH", &format!("/channels/{GENERAL}"));
    assert_eq!(patch.len(), 1);
    assert_eq!(
        patch[0].body,
        json!({"permission_overwrites": serde_json::to_value(&app.channels.by_id[&LOBBY].permission_overwrites).unwrap()})
    );
    rig.send(AdminAction::CloseSettings).await;
    rig.wait_for("channel settings closed", |app| {
        app.admin.channel_settings.is_none()
    })
    .await;

    // Drag #general below #announcements, then into "Quiet corner".
    let app = rig.app();
    assert!(admin::reorder::draggable(&app, GENERAL));
    for (target, parent) in [
        (MoveTarget::After(ANNOUNCEMENTS), LOBBY),
        (MoveTarget::IntoCategory(QUIET_CORNER), QUIET_CORNER),
    ] {
        let app = rig.app();
        assert!(admin::reorder::accepts(&app, GENERAL, target));
        let before = rig.recorded().len();
        rig.send(AdminAction::MoveChannel(ChannelMove {
            channel: GENERAL,
            target,
        }))
        .await;
        rig.new_requests("the drop", before, 1).await;
        let app = rig
            .wait_for("the drop confirmed by CHANNEL_UPDATE_BULK", |app| {
                app.admin.reorder.is_none()
                    && app.channels.by_id[&GENERAL].parent_id == Some(parent)
                    && match target {
                        MoveTarget::After(sibling) => {
                            app.channels.by_id[&GENERAL].position
                                > app.channels.by_id[&sibling].position
                        }
                        _ => true,
                    }
            })
            .await;
        let patch = rig.requests_to(before, "PATCH", &format!("/guilds/{FORKED}/channels"));
        assert_eq!(patch.len(), 1, "{target:?}");
        let elements = patch[0].body.as_array().expect("an array");
        assert_eq!(elements.len(), 1, "one element, as the original");
        assert_eq!(id(&elements[0]["id"]), GENERAL);
        assert_eq!(id(&elements[0]["parent_id"]), parent);
        if let MoveTarget::After(sibling) = target {
            assert_eq!(id(&elements[0]["preceding_sibling_id"]), sibling);
            let general = &app.channels.by_id[&GENERAL];
            let announcements = &app.channels.by_id[&ANNOUNCEMENTS];
            assert!(
                general.position > announcements.position,
                "below #announcements"
            );
        } else {
            let general = &app.channels.by_id[&GENERAL];
            let off_topic = &app.channels.by_id[&OFF_TOPIC];
            assert_eq!(general.parent_id, off_topic.parent_id);
        }
    }

    // Another client swaps #general and #announcements: the sidebar follows.
    let app = rig.app();
    let (general, announcements) = (
        app.channels.by_id[&GENERAL].position,
        app.channels.by_id[&ANNOUNCEMENTS].position,
    );
    rig.handle
        .admin_script()
        .unwrap()
        .trigger("other-client-reorders-channels")
        .expect("the scripted reorder");
    rig.wait_for("the other client's order", |app| {
        app.channels.by_id[&GENERAL].position == announcements
            && app.channels.by_id[&ANNOUNCEMENTS].position == general
    })
    .await;

    // Duplicate #off-topic, then delete the copy through its confirm.
    rig.send(AdminAction::Channel(ChannelAdminAction::OpenDuplicate {
        channel_id: OFF_TOPIC,
    }))
    .await;
    rig.send(AdminAction::Channel(ChannelAdminAction::Duplicate {
        channel_id: OFF_TOPIC,
        name: "off-topic-2".to_owned(),
    }))
    .await;
    let app = rig
        .wait_for("the copy in the sidebar", |app| {
            app.channels
                .by_id
                .values()
                .any(|channel| channel.name.as_deref() == Some("off-topic-2"))
        })
        .await;
    let copy = app
        .channels
        .by_id
        .values()
        .find(|channel| channel.name.as_deref() == Some("off-topic-2"))
        .unwrap()
        .clone();
    assert_eq!(copy.parent_id, Some(QUIET_CORNER));
    let named = |sent: &Value| sent["request"]["name"] == "off-topic-2";
    let created = rig
        .sent_when("POST", &format!("/guilds/{FORKED}/channels"), |sent| {
            sent.iter().any(named)
        })
        .await;
    assert_eq!(created.iter().filter(|sent| named(sent)).count(), 1);
    let body = &created.iter().find(|sent| named(sent)).unwrap()["request"];
    assert_eq!(id(&body["parent_id"]), QUIET_CORNER);

    let delete = action_of(find(
        &menus::channel(&app, copy.id),
        &MenuItemId::DELETE_CHANNEL,
    ));
    rig.user(delete).await;
    rig.wait_for("the delete confirm", |app| {
        matches!(app.chat.confirm, Some(Confirm::DeleteChannel { channel_id }) if channel_id == copy.id)
    })
    .await;
    rig.send(AdminAction::Channel(ChannelAdminAction::Delete {
        channel_id: copy.id,
        confirmed: true,
    }))
    .await;
    rig.wait_for("the copy deleted", |app| {
        !app.channels.by_id.contains_key(&copy.id)
    })
    .await;
    let deleted = rig
        .sent_when("DELETE", &format!("/channels/{}", copy.id), |sent| {
            !sent.is_empty()
        })
        .await;
    assert_eq!(deleted.len(), 1);
    rig.finish().await;
}

// ---------------------------------------------------------------------------------------
// 2. Roles

#[tokio::test(flavor = "multi_thread")]
async fn roles_as_owner() {
    let rig = Rig::start("serveradmin");
    rig.logged_in().await;
    rig.open_guild_settings(FORKED, GuildTab::Roles).await;

    let before = rig.recorded().len();
    rig.send(AdminAction::Role(RoleAction::Create)).await;
    let app = rig
        .wait_for("the new role selected", |app| {
            app.guilds.by_id[&FORKED]
                .roles
                .values()
                .any(|role| role.name == admin::roles::NEW_ROLE)
                && app.admin.guild_settings.as_ref().is_some_and(|s| {
                    s.roles.selected.is_some_and(|id| {
                        app.guilds.by_id[&FORKED]
                            .roles
                            .get(&id)
                            .is_some_and(|role| role.name == admin::roles::NEW_ROLE)
                    })
                })
        })
        .await;
    let created = app
        .admin
        .guild_settings
        .as_ref()
        .unwrap()
        .roles
        .selected
        .unwrap();
    let post = rig.requests_to(before, "POST", &format!("/guilds/{FORKED}/roles"));
    assert_eq!(post.len(), 1);
    assert_eq!(post[0].body, json!({"name": "New role"}));

    rig.send(AdminAction::Role(RoleAction::Edit(RoleEdit {
        name: Some("Testers".to_owned()),
        color: Some(0x00ff_8800),
        ..RoleEdit::default()
    })))
    .await;
    rig.send(AdminAction::Role(RoleAction::TogglePermission(
        Permissions::MANAGE_MESSAGES,
    )))
    .await;
    rig.send(AdminAction::Role(RoleAction::Move(RoleMove {
        role: created,
        target: RoleMoveTarget::Above(HELPERS),
    })))
    .await;
    rig.wait_for("the roles tab dirty, with the order", |app| {
        app.admin
            .guild_settings
            .as_ref()
            .is_some_and(|s| s.roles.dirty() && s.roles.order.is_some())
    })
    .await;
    let before = rig.recorded().len();
    rig.send(AdminAction::Form(FormAction::Save)).await;
    let app = rig
        .wait_for("the role saved above Helpers", |app| {
            let roles = &app.guilds.by_id[&FORKED].roles;
            roles.get(&created).is_some_and(|role| {
                role.name == "Testers"
                    && role.permissions.contains(Permissions::MANAGE_MESSAGES)
                    && role.position > roles[&HELPERS].position
            }) && app
                .admin
                .guild_settings
                .as_ref()
                .is_some_and(|s| !s.roles.dirty() && !s.roles.saving)
        })
        .await;
    let sent = rig.new_requests("the PATCHes", before, 2).await;
    assert_eq!(
        (sent[0].method.as_str(), sent[0].path.as_str()),
        (
            "PATCH",
            format!("/api/v1/guilds/{FORKED}/roles/{created}").as_str()
        ),
        "the role first"
    );
    assert_eq!(sent[0].body["name"], "Testers");
    assert_eq!(sent[0].body["color"], 0x00ff_8800);
    let permissions: u64 = sent[0].body["permissions"]
        .as_str()
        .expect("a decimal string")
        .parse()
        .unwrap();
    assert!(Permissions::from_bits_retain(permissions).contains(Permissions::MANAGE_MESSAGES));
    assert_eq!(
        (sent[1].method.as_str(), sent[1].path.as_str()),
        ("PATCH", format!("/api/v1/guilds/{FORKED}/roles").as_str()),
        "then the order"
    );
    let order = sent[1].body.as_array().expect("the positions");
    assert!(
        order.iter().all(|entry| id(&entry["id"]) != FORKED),
        "@everyone left out"
    );
    let position = |role: Snowflake| {
        order
            .iter()
            .find(|entry| id(&entry["id"]) == role)
            .and_then(|entry| entry["position"].as_i64())
            .unwrap()
    };
    assert!(position(created) > position(HELPERS));
    assert!(app.guilds.by_id[&FORKED].roles[&created].color == 0x00ff_8800);

    // Duplicate, then delete the copy through its confirm.
    let before = rig.recorded().len();
    rig.send(AdminAction::Role(RoleAction::Duplicate(created)))
        .await;
    let app = rig
        .wait_for("the copy", |app| {
            app.guilds.by_id[&FORKED]
                .roles
                .values()
                .any(|role| role.name == "Testers copy")
        })
        .await;
    let copy = app.guilds.by_id[&FORKED]
        .roles
        .values()
        .find(|role| role.name == "Testers copy")
        .unwrap()
        .clone();
    assert_eq!(copy.color, 0x00ff_8800);
    let post = rig.requests_to(before, "POST", &format!("/guilds/{FORKED}/roles"));
    assert_eq!(post.len(), 1);
    assert_eq!(post[0].body["name"], "Testers copy");

    rig.send(AdminAction::Role(RoleAction::Delete {
        role_id: copy.id,
        confirmed: false,
    }))
    .await;
    rig.wait_for("the delete confirm", |app| {
        matches!(app.chat.confirm, Some(Confirm::DeleteRole { role_id, .. }) if role_id == copy.id)
    })
    .await;
    rig.send(AdminAction::Role(RoleAction::Delete {
        role_id: copy.id,
        confirmed: true,
    }))
    .await;
    rig.wait_for("the copy deleted", |app| {
        !app.guilds.by_id[&FORKED].roles.contains_key(&copy.id)
    })
    .await;
    assert_eq!(
        rig.requests_to(
            before,
            "DELETE",
            &format!("/guilds/{FORKED}/roles/{}", copy.id)
        )
        .len(),
        1
    );
    rig.finish().await;
}

// ---------------------------------------------------------------------------------------
// 3. Member moderation

#[tokio::test(flavor = "multi_thread")]
async fn members_as_owner() {
    let rig = Rig::start("serveradmin");
    rig.logged_in().await;
    let app = rig.show_members(&[MALLORY, LINUS]).await;

    // "Roles ▸" of the user menu: tick Helpers on mallory, and untick it.
    assert!(!member_roles(&app, MALLORY).contains(&HELPERS));
    let toggle = |app: &App| {
        let menu = menus::user(app, in_forked(MALLORY));
        let MenuItemKind::Submenu { items, .. } = &find(&menu, &MenuItemId::ROLES).kind else {
            panic!("Roles ▸ is a submenu");
        };
        let row = items
            .iter()
            .find(|item| item.id.as_str() == format!("role-{HELPERS}"))
            .expect("Helpers in Roles ▸");
        action_of(row)
    };
    let before = rig.recorded().len();
    rig.user(toggle(&app)).await;
    let app = rig
        .wait_for("Helpers given", |app| {
            member_roles(app, MALLORY).contains(&HELPERS)
        })
        .await;
    assert_eq!(
        rig.requests_to(
            before,
            "PUT",
            &format!("/guilds/{FORKED}/members/{MALLORY}/roles/{HELPERS}")
        )
        .len(),
        1
    );
    rig.user(toggle(&app)).await;
    rig.wait_for("Helpers taken", |app| {
        !member_roles(app, MALLORY).contains(&HELPERS)
    })
    .await;

    // Nickname.
    let app = rig.app();
    let open = action_of(find(
        &menus::user(&app, in_forked(LINUS)),
        &MenuItemId::CHANGE_NICKNAME,
    ));
    rig.user(open).await;
    rig.wait_for("the nickname modal", |app| {
        matches!(app.admin.moderation, Some(ModerationModal::Nickname { user_id, .. }) if user_id == LINUS)
    })
    .await;
    let before = rig.recorded().len();
    rig.send(AdminAction::Member(MemberAction::SetNickname(
        "Lin".to_owned(),
    )))
    .await;
    rig.wait_for("the nickname in the store", |app| {
        app.guilds.by_id[&FORKED].members[&LINUS].nick.as_deref() == Some("Lin")
            && app.admin.moderation.is_none()
    })
    .await;
    let member_path = format!("/guilds/{FORKED}/members/{LINUS}");
    let patch = rig.requests_to(before, "PATCH", &member_path);
    assert_eq!(patch.len(), 1);
    assert_eq!(patch[0].body, json!({"nick": "Lin"}));

    // A 10-minute timeout with a reason.
    let app = rig.app();
    let open = action_of(find(
        &menus::user(&app, in_forked(LINUS)),
        &MenuItemId::TIMEOUT_MEMBER,
    ));
    rig.user(open).await;
    rig.wait_for("the timeout modal", |app| {
        matches!(app.admin.moderation, Some(ModerationModal::Timeout { .. }))
    })
    .await;
    let before = rig.recorded().len();
    rig.send(AdminAction::Member(MemberAction::Timeout {
        duration: Duration::from_secs(600),
        reason: "Cool down".to_owned(),
    }))
    .await;
    rig.wait_for("timed out in the store", |app| {
        app.guilds.by_id[&FORKED].members[&LINUS]
            .communication_disabled_until
            .is_some()
            && app.admin.moderation.is_none()
    })
    .await;
    let patch = rig.requests_to(before, "PATCH", &member_path);
    assert_eq!(patch.len(), 1);
    assert_eq!(patch[0].body["timeout_reason"], "Cool down");
    let until: Timestamp =
        serde_json::from_value(patch[0].body["communication_disabled_until"].clone())
            .expect("a timestamp");
    let now = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .expect("after 1970")
        .as_millis();
    let ahead = (until.unix_millis() - i64::try_from(now).unwrap()) / 1000;
    assert!((570..=610).contains(&ahead), "10 minutes: {ahead} s");

    // Its removal, through its confirm.
    let app = rig.app();
    let remove = action_of(find(
        &menus::user(&app, in_forked(LINUS)),
        &MenuItemId::REMOVE_TIMEOUT,
    ));
    rig.user(remove).await;
    rig.wait_for("the remove-timeout confirm", |app| {
        matches!(app.chat.confirm, Some(Confirm::RemoveTimeout { .. }))
    })
    .await;
    let before = rig.recorded().len();
    rig.send(AdminAction::Member(MemberAction::RemoveTimeout {
        guild_id: FORKED,
        user_id: LINUS,
        confirmed: true,
    }))
    .await;
    rig.wait_for("the timeout gone", |app| {
        app.guilds.by_id[&FORKED].members[&LINUS]
            .communication_disabled_until
            .is_none()
    })
    .await;
    let patch = rig.requests_to(before, "PATCH", &member_path);
    assert_eq!(patch.len(), 1);
    assert_eq!(patch[0].body, json!({"communication_disabled_until": null}));

    // Kick mallory.
    let app = rig.app();
    let kick = action_of(find(
        &menus::user(&app, in_forked(MALLORY)),
        &MenuItemId::KICK_MEMBER,
    ));
    rig.user(kick).await;
    rig.wait_for("the kick confirm", |app| {
        matches!(app.chat.confirm, Some(Confirm::KickMember { .. }))
    })
    .await;
    let before = rig.recorded().len();
    rig.send(AdminAction::Member(MemberAction::Kick {
        guild_id: FORKED,
        user_id: MALLORY,
        confirmed: true,
    }))
    .await;
    rig.wait_for("mallory gone", |app| {
        !app.guilds.by_id[&FORKED].members.contains_key(&MALLORY)
    })
    .await;
    assert_eq!(
        rig.requests_to(
            before,
            "DELETE",
            &format!("/guilds/{FORKED}/members/{MALLORY}")
        )
        .len(),
        1
    );

    // Ban linus for 1 day, deleting 1 hour of messages.
    let app = rig.app();
    let ban = action_of(find(
        &menus::user(&app, in_forked(LINUS)),
        &MenuItemId::BAN_MEMBER,
    ));
    rig.user(ban).await;
    rig.wait_for("the ban modal", |app| {
        matches!(app.admin.moderation, Some(ModerationModal::Ban { .. }))
    })
    .await;
    let before = rig.recorded().len();
    rig.send(AdminAction::Member(MemberAction::Ban(BanForm {
        duration_seconds: 86_400,
        delete_message_seconds: 3_600,
        reason: "Spamming".to_owned(),
    })))
    .await;
    rig.wait_for("linus gone", |app| {
        !app.guilds.by_id[&FORKED].members.contains_key(&LINUS) && app.admin.moderation.is_none()
    })
    .await;
    let put = rig.requests_to(before, "PUT", &format!("/guilds/{FORKED}/bans/{LINUS}"));
    assert_eq!(put.len(), 1);
    assert_eq!(
        put[0].body,
        json!({"delete_message_seconds": 3_600, "reason": "Spamming", "ban_duration_seconds": 86_400})
    );
    rig.finish().await;
}

// ---------------------------------------------------------------------------------------
// 4. Bans and invites

fn bans(app: &App) -> Option<Vec<Snowflake>> {
    match &app.admin.guild_settings.as_ref()?.bans {
        Loadable::Loaded(bans) => Some(bans.iter().map(|ban| ban.user.id).collect()),
        _ => None,
    }
}

fn invites(app: &App) -> Option<Vec<String>> {
    match &app.admin.guild_settings.as_ref()?.invites {
        Loadable::Loaded(invites) => Some(
            invites
                .iter()
                .map(|invite| invite.invite.code.clone())
                .collect(),
        ),
        _ => None,
    }
}

fn invites_paused(app: &App) -> bool {
    app.guilds.by_id[&FORKED]
        .guild
        .features
        .iter()
        .any(|feature| feature == guild_features::INVITES_DISABLED)
}

#[tokio::test(flavor = "multi_thread")]
async fn bans_and_invites_as_owner() {
    let rig = Rig::start("serveradmin");
    rig.logged_in().await;

    rig.open_guild_settings(FORKED, GuildTab::Bans).await;
    rig.wait_for("the bans", |app| {
        bans(app).is_some_and(|bans| bans.len() == 3 && bans.contains(&SPAMFARM))
    })
    .await;
    rig.send(AdminAction::Bans(BanListAction::Details(SPAMFARM)))
        .await;
    rig.wait_for("the ban's details", |app| {
        matches!(
            app.admin.moderation,
            Some(ModerationModal::BanDetails { .. })
        ) && admin::bans::details_model(app).is_some()
    })
    .await;
    rig.send(AdminAction::CloseModal).await;
    let before = rig.recorded().len();
    rig.send(AdminAction::Bans(BanListAction::Revoke {
        user_id: SPAMFARM,
        confirmed: true,
    }))
    .await;
    rig.wait_for("the ban revoked", |app| {
        bans(app).is_some_and(|bans| bans.len() == 2 && !bans.contains(&SPAMFARM))
    })
    .await;
    assert_eq!(
        rig.requests_to(
            before,
            "DELETE",
            &format!("/guilds/{FORKED}/bans/{SPAMFARM}")
        )
        .len(),
        1
    );

    rig.send(AdminAction::SelectTab(SettingsTabRef::Guild(
        GuildTab::Invites,
    )))
    .await;
    let app = rig
        .wait_for("the invites", |app| {
            invites(app).is_some_and(|invites| invites.iter().any(|c| c == INVITE))
        })
        .await;
    let listed = invites(&app).unwrap().len();
    let before = rig.recorded().len();
    rig.send(AdminAction::Invites(InviteListAction::Revoke {
        code: INVITE.to_owned(),
        confirmed: true,
    }))
    .await;
    rig.wait_for("the invite revoked", |app| {
        invites(app).is_some_and(|invites| {
            invites.len() == listed - 1 && !invites.iter().any(|c| c == INVITE)
        })
    })
    .await;
    assert_eq!(
        rig.requests_to(before, "DELETE", &format!("/invites/{INVITE}"))
            .len(),
        1
    );

    // Pause invites, then enable them again: the features list, one name apart.
    let features = rig.app().guilds.by_id[&FORKED].guild.features.clone();
    for paused in [true, false] {
        let before = rig.recorded().len();
        rig.send(AdminAction::Invites(InviteListAction::SetPaused {
            guild_id: FORKED,
            paused,
            confirmed: true,
        }))
        .await;
        rig.wait_for("invites paused or enabled", |app| {
            invites_paused(app) == paused
        })
        .await;
        let patch = rig.requests_to(before, "PATCH", &format!("/guilds/{FORKED}"));
        assert_eq!(patch.len(), 1);
        let sent: Vec<String> =
            serde_json::from_value(patch[0].body["features"].clone()).expect("the features list");
        let mut expected = features.clone();
        if paused {
            expected.push(guild_features::INVITES_DISABLED.to_owned());
        }
        let mut sorted = sent.clone();
        sorted.sort();
        expected.sort();
        assert_eq!(sorted, expected, "paused: {paused}");
    }
    rig.finish().await;
}

// ---------------------------------------------------------------------------------------
// 5. Overview

#[tokio::test(flavor = "multi_thread")]
async fn overview_as_owner() {
    let rig = Rig::start("serveradmin");
    let app = rig.logged_in().await;
    let guild = app.guilds.by_id[&FORKED].guild.clone();
    assert!(
        !guild
            .features
            .iter()
            .any(|feature| feature == guild_features::TEXT_CHANNEL_FLEXIBLE_NAMES)
    );
    rig.open_guild_settings(FORKED, GuildTab::Overview).await;
    for edit in [
        FieldEdit::Name("Forked & Friends".to_owned()),
        FieldEdit::AfkTimeout(1_800),
        FieldEdit::HideJoinMessages(false),
        FieldEdit::FlexibleChannelNames(true),
    ] {
        rig.send(AdminAction::Form(FormAction::Edit(edit))).await;
    }
    rig.wait_for("the overview dirty", |app| {
        app.admin
            .guild_settings
            .as_ref()
            .is_some_and(|s| s.overview.dirty())
    })
    .await;
    let before = rig.recorded().len();
    rig.send(AdminAction::Form(FormAction::Save)).await;
    let app = rig
        .wait_for("the overview saved", |app| {
            let guild = &app.guilds.by_id[&FORKED].guild;
            guild.name == "Forked & Friends"
                && app
                    .admin
                    .guild_settings
                    .as_ref()
                    .is_some_and(|s| !s.overview.dirty())
        })
        .await;
    let patch = rig.requests_to(before, "PATCH", &format!("/guilds/{FORKED}"));
    assert_eq!(patch.len(), 1, "one save");
    let body = patch[0].body.as_object().expect("an object");
    let mut keys: Vec<&str> = body.keys().map(String::as_str).collect();
    keys.sort_unstable();
    assert_eq!(
        keys,
        ["afk_timeout", "features", "name", "system_channel_flags"],
        "only the changed fields"
    );
    assert_eq!(body["name"], "Forked & Friends");
    assert_eq!(body["afk_timeout"], 1_800);
    assert_eq!(body["system_channel_flags"], 0, "join messages shown");
    let sent: Vec<String> = serde_json::from_value(body["features"].clone()).unwrap();
    let added: Vec<&String> = sent
        .iter()
        .filter(|f| !guild.features.contains(f))
        .collect();
    let removed: Vec<&String> = guild
        .features
        .iter()
        .filter(|f| !sent.contains(f))
        .collect();
    assert_eq!(added, [guild_features::TEXT_CHANNEL_FLEXIBLE_NAMES]);
    assert!(removed.is_empty(), "the whole list, one name added");
    let saved = &app.guilds.by_id[&FORKED].guild;
    assert_eq!(saved.afk_timeout, 1_800);
    assert!(
        saved
            .features
            .iter()
            .any(|feature| feature == guild_features::TEXT_CHANNEL_FLEXIBLE_NAMES)
    );
    rig.finish().await;
}

// ---------------------------------------------------------------------------------------
// 6. Members page

fn members_page_loaded(app: &App) -> Option<(u32, u32)> {
    let page = app.admin.members_page.as_ref()?;
    match &page.result {
        Loadable::Loaded(response) if !response.indexing => {
            Some((page.page, response.total_result_count))
        }
        _ => None,
    }
}

#[tokio::test(flavor = "multi_thread")]
async fn members_page_as_owner() {
    let rig = Rig::start("serveradmin");
    rig.logged_in().await;
    rig.handle.admin_script().unwrap().index_members_first();
    let search = format!("/guilds/{FORKED}/members-search");

    let before = rig.recorded().len();
    rig.send(AdminAction::MembersPage(MembersPageAction::Open {
        guild_id: FORKED,
    }))
    .await;
    rig.wait_for("the server indexing", |app| {
        app.admin.members_page.as_ref().is_some_and(
            |page| matches!(&page.result, Loadable::Loaded(response) if response.indexing),
        )
    })
    .await;
    let mut snapshots = rig.handle.snapshots();
    let app = tokio::time::timeout(
        INDEXING_STEP,
        snapshots.wait_for(|app| members_page_loaded(app).is_some()),
    )
    .await
    .expect("the page after indexing")
    .expect("the runtime runs")
    .clone();
    let (page, total) = members_page_loaded(&app).unwrap();
    assert_eq!((page, total), (0, 40));
    assert!(
        rig.requests_to(before, "POST", &search).len() >= 2,
        "asked again"
    );

    // Page 2.
    let before = rig.recorded().len();
    rig.send(AdminAction::MembersPage(MembersPageAction::Page(1)))
        .await;
    rig.wait_for("page 2", |app| {
        members_page_loaded(app).is_some_and(|(page, _)| page == 1)
    })
    .await;
    let sent = rig.requests_to(before, "POST", &search);
    assert_eq!(sent.last().unwrap().body["offset"], 25);

    // A role filter, then a search by name: each starts again from the first page.
    let before = rig.recorded().len();
    rig.send(AdminAction::MembersPage(MembersPageAction::SetRoles(vec![
        HELPERS,
    ])))
    .await;
    rig.wait_for("the Helpers", |app| {
        members_page_loaded(app).is_some_and(|(page, total)| page == 0 && total < 40)
    })
    .await;
    let sent = rig.requests_to(before, "POST", &search);
    let body = &sent.last().unwrap().body;
    assert_eq!(body["role_ids"], json!([HELPERS.to_string()]));
    assert_eq!(body["offset"], 0);

    let before = rig.recorded().len();
    rig.send(AdminAction::MembersPage(MembersPageAction::Query(
        "linus".to_owned(),
    )))
    .await;
    rig.new_requests("the search after the debounce", before, 1)
        .await;
    let app = rig
        .wait_for("linus found", |app| {
            app.admin.members_page.as_ref().is_some_and(|page| {
                matches!(&page.result, Loadable::Loaded(response)
                    if response.members.len() == 1)
            })
        })
        .await;
    let sent = rig.requests_to(before, "POST", &search);
    assert_eq!(sent.last().unwrap().body["query"], "linus");
    let Loadable::Loaded(response) = &app.admin.members_page.as_ref().unwrap().result else {
        unreachable!()
    };
    assert_eq!(response.members[0].user_id, LINUS);
    // The row menu is the member menu.
    let row = admin::members::row_menu(&app, LINUS);
    assert_eq!(
        admin_ids(&row),
        admin_ids(&menus::user(&app, in_forked(LINUS)))
    );
    rig.finish().await;
}

// ---------------------------------------------------------------------------------------
// 7. The identity check

async fn delete_guild(rig: &Rig, guild_id: Snowflake) {
    rig.send(AdminAction::DeleteGuild {
        guild_id,
        confirmed: false,
    })
    .await;
    rig.wait_for("the delete confirm", |app| {
        matches!(app.chat.confirm, Some(Confirm::DeleteGuild { guild_id: g }) if g == guild_id)
    })
    .await;
    rig.send(AdminAction::DeleteGuild {
        guild_id,
        confirmed: true,
    })
    .await;
}

async fn wait_prompt(rig: &Rig) -> AppSnapshot {
    rig.wait_for("the identity check", |app| app.admin.sudo.prompt.is_some())
        .await
}

#[tokio::test(flavor = "multi_thread")]
async fn identity_check_as_owner() {
    let rig = Rig::start("serveradmin_acceptance");
    rig.logged_in().await;
    let app = rig.show_members(&[GRACE]).await;
    assert!(app.guilds.by_id.contains_key(&THROWAWAY) && app.guilds.by_id.contains_key(&SCRATCH));

    // Transfer Forked to grace, from the user menu, with the scenario's password.
    let open = action_of(find(
        &menus::user(&app, in_forked(GRACE)),
        &MenuItemId::TRANSFER_OWNERSHIP,
    ));
    rig.user(open).await;
    rig.wait_for("the transfer modal", |app| {
        matches!(app.admin.moderation, Some(ModerationModal::Transfer { user_id, .. }) if user_id == GRACE)
    })
    .await;
    rig.send(AdminAction::Member(MemberAction::Transfer {
        confirmed: true,
    }))
    .await;
    let app = wait_prompt(&rig).await;
    let model = admin::sudo::model(&app).expect("the modal");
    assert_eq!(model.title, "Verify it's you");
    assert_eq!(model.field_label, Some("Password"));
    assert!(!rig.tokens.holds());
    let before = rig.recorded().len();
    rig.send(AdminAction::Sudo(SudoAction::Submit(password(
        DEMO_PASSWORD,
    ))))
    .await;
    rig.wait_for("grace owns Forked", |app| {
        app.guilds.by_id[&FORKED].guild.owner_id == GRACE && app.admin.sudo.prompt.is_none()
    })
    .await;
    let transfer = rig.requests_to(
        before,
        "POST",
        &format!("/guilds/{FORKED}/transfer-ownership"),
    );
    assert_eq!(transfer.len(), 1);
    assert_eq!(
        transfer[0].body,
        json!({"new_owner_id": GRACE.to_string(), "password": DEMO_PASSWORD}),
        "the request replayed unchanged, plus the password"
    );
    rig.token_held().await;

    // Four minutes later, deleting "Throwaway" asks nothing: the held token goes along.
    rig.advance(Duration::from_secs(240)).await;
    let before = rig.recorded().len();
    delete_guild(&rig, THROWAWAY).await;
    rig.wait_for("Throwaway deleted without a prompt", |app| {
        assert!(
            app.admin.sudo.prompt.is_none(),
            "asked again within 4.5 minutes"
        );
        // Answered too (the answer's token is kept before the store hears of it).
        !app.guilds.by_id.contains_key(&THROWAWAY) && app.admin.sudo.kept_requests().count() == 0
    })
    .await;
    let deleted = rig.requests_to(before, "POST", &format!("/guilds/{THROWAWAY}/delete"));
    assert_eq!(deleted.len(), 1);
    assert_eq!(deleted[0].body, json!({}), "no answer in the body");
    assert!(deleted[0].sudo_token.is_some(), "the held token was sent");

    // After the token's 4.5 minutes, deleting "Scratch" asks again; a wrong password first.
    rig.advance(SUDO_TOKEN_LIFETIME).await;
    assert!(!rig.tokens.holds(), "expired");
    let before = rig.recorded().len();
    delete_guild(&rig, SCRATCH).await;
    wait_prompt(&rig).await;
    rig.send(AdminAction::Sudo(SudoAction::Submit(password(
        WRONG_PASSWORD,
    ))))
    .await;
    let app = rig
        .wait_for("the field's error", |app| {
            app.admin
                .sudo
                .prompt
                .as_ref()
                .is_some_and(|prompt| prompt.error.is_some() && prompt.attempts == 1)
        })
        .await;
    assert_eq!(
        app.admin.sudo.prompt.as_ref().unwrap().error.as_deref(),
        Some("Invalid password.")
    );
    assert!(app.guilds.by_id.contains_key(&SCRATCH));
    rig.send(AdminAction::Sudo(SudoAction::Submit(password(
        DEMO_PASSWORD,
    ))))
    .await;
    rig.wait_for("Scratch deleted", |app| {
        !app.guilds.by_id.contains_key(&SCRATCH) && app.admin.sudo.prompt.is_none()
    })
    .await;
    let deleted = rig.requests_to(before, "POST", &format!("/guilds/{SCRATCH}/delete"));
    assert_eq!(deleted.len(), 1, "only the accepted answer");
    assert_eq!(deleted[0].body, json!({"password": DEMO_PASSWORD}));
    assert!(
        deleted[0].sudo_token.is_none(),
        "the expired token stays home"
    );
    rig.finish().await;
}

#[tokio::test(flavor = "multi_thread")]
async fn identity_check_with_an_authenticator() {
    // The account has an authenticator: the check asks for its code, a wrong one is refused
    // on the field, the right one deletes the community (#792).
    let rig = Rig::start("serveradmin_acceptance_2fa");
    let app = rig.logged_in().await;
    assert!(app.session.user().is_some_and(|me| me.mfa_enabled));
    let before = rig.recorded().len();
    delete_guild(&rig, THROWAWAY).await;
    let app = wait_prompt(&rig).await;
    let model = admin::sudo::model(&app).expect("the modal");
    assert_eq!(model.field_label, Some("Authenticator code"));
    assert_eq!(model.placeholder, Some("6-digit code"));
    rig.send(AdminAction::Sudo(SudoAction::Submit(code("123456"))))
        .await;
    let app = rig
        .wait_for("the field's error", |app| {
            app.admin
                .sudo
                .prompt
                .as_ref()
                .is_some_and(|prompt| prompt.error.is_some() && prompt.attempts == 1)
        })
        .await;
    assert_eq!(
        app.admin.sudo.prompt.as_ref().unwrap().error.as_deref(),
        Some("Invalid MFA code.")
    );
    assert!(app.guilds.by_id.contains_key(&THROWAWAY));
    rig.send(AdminAction::Sudo(SudoAction::Submit(code(MFA_CODE))))
        .await;
    rig.wait_for("Throwaway deleted", |app| {
        !app.guilds.by_id.contains_key(&THROWAWAY) && app.admin.sudo.prompt.is_none()
    })
    .await;
    let deleted = rig.requests_to(before, "POST", &format!("/guilds/{THROWAWAY}/delete"));
    assert_eq!(deleted.len(), 1, "only the accepted answer");
    assert_eq!(
        deleted[0].body,
        json!({"mfa_method": "totp", "mfa_code": MFA_CODE})
    );
    rig.token_held().await;
    rig.finish().await;
}

// ---------------------------------------------------------------------------------------
// 8. Logout

#[tokio::test(flavor = "multi_thread")]
async fn logout_drops_the_sudo_token() {
    let rig = Rig::start("serveradmin_acceptance");
    rig.logged_in().await;
    delete_guild(&rig, THROWAWAY).await;
    wait_prompt(&rig).await;
    rig.send(AdminAction::Sudo(SudoAction::Submit(password(
        DEMO_PASSWORD,
    ))))
    .await;
    rig.wait_for("Throwaway deleted", |app| {
        !app.guilds.by_id.contains_key(&THROWAWAY)
    })
    .await;
    rig.token_held().await;

    // The session ends through the runtime: the token is gone at once.
    rig.user(UserAction::Logout).await;
    rig.wait_for("logged out", |app| {
        matches!(app.session.auth, Auth::LoggedOut { .. })
    })
    .await;
    assert!(!rig.tokens.holds(), "the logout dropped the sudo token");
    // The logout's request is sent after the store has logged out. The devserver hands a
    // login the session token its user already has, so a login sent before the logout
    // reached the server got the token the logout then ended, and the next session was
    // expired at once (#1338). A user logs in again after the logout went out.
    rig.sent_when("POST", "/auth/logout", |sent| !sent.is_empty())
        .await;

    // The next session is asked again, and sends no token, well within 4.5 minutes.
    rig.user(UserAction::SubmitLogin {
        login: DEMO_LOGIN.to_owned(),
        password: SecretString::from(DEMO_PASSWORD.to_owned()),
    })
    .await;
    rig.logged_in().await;
    assert!(!rig.tokens.holds());
    let before = rig.recorded().len();
    delete_guild(&rig, SCRATCH).await;
    wait_prompt(&rig).await;
    assert!(
        rig.requests_to(before, "POST", &format!("/guilds/{SCRATCH}/delete"))
            .is_empty(),
        "refused, not accepted with the old token"
    );
    rig.send(AdminAction::Sudo(SudoAction::Submit(password(
        DEMO_PASSWORD,
    ))))
    .await;
    rig.wait_for("Scratch deleted", |app| {
        !app.guilds.by_id.contains_key(&SCRATCH)
    })
    .await;
    let deleted = rig.requests_to(before, "POST", &format!("/guilds/{SCRATCH}/delete"));
    assert_eq!(deleted.len(), 1);
    assert!(deleted[0].sudo_token.is_none());
    rig.finish().await;
}

// ---------------------------------------------------------------------------------------
// The moderator

#[tokio::test(flavor = "multi_thread")]
async fn moderator_sees_the_hierarchy() {
    let rig = Rig::start("serveradmin_moderator");
    let app = rig.logged_in().await;
    assert_ne!(app.guilds.by_id[&FORKED].guild.owner_id, ME);

    // No Overview, Moderation or Invites tab.
    rig.open_guild_settings(FORKED, GuildTab::Roles).await;
    let app = rig.app();
    let settings = admin::guild::settings_model(&app).expect("community settings");
    let tabs: Vec<GuildTab> = settings
        .nav
        .iter()
        .flat_map(|group| group.tabs.iter().copied())
        .collect();
    for absent in [GuildTab::Overview, GuildTab::Moderation, GuildTab::Invites] {
        assert!(!tabs.contains(&absent), "{absent:?} shown to a moderator");
    }
    assert!(tabs.contains(&GuildTab::Roles));

    // Roles at or above the user's locked.
    let roles = admin::roles::model(&app).expect("the Roles tab");
    let locked = |id: Snowflake| roles.list.iter().find(|row| row.id == id).unwrap().locked;
    assert!(locked(ADMINS) && locked(MODERATORS));
    assert!(!locked(HELPERS) && !locked(MEMBERS));

    // Helpers' switches: what the user lacks is disabled, with the reason.
    rig.send(AdminAction::Role(RoleAction::Select(HELPERS)))
        .await;
    let app = rig
        .wait_for("Helpers selected", |app| {
            app.admin
                .guild_settings
                .as_ref()
                .is_some_and(|s| s.roles.selected == Some(HELPERS))
        })
        .await;
    let editor = admin::roles::model(&app)
        .and_then(|model| model.editor)
        .expect("the editor");
    assert!(editor.can_edit && !editor.locked);
    let switch = |permission: Permissions| {
        editor
            .groups
            .iter()
            .flat_map(|group| group.rows.iter())
            .find(|row| row.permission == permission)
            .unwrap_or_else(|| panic!("no switch for {permission:?}"))
            .clone()
    };
    let manage_guild = switch(Permissions::MANAGE_GUILD);
    assert_eq!(
        manage_guild.disabled,
        Some(DisabledReason::CannotGrantWhatYouLack)
    );
    assert_eq!(
        manage_guild.disabled_text(),
        Some("You cannot grant a permission you don't have")
    );
    assert_eq!(switch(Permissions::KICK_MEMBERS).disabled, None);
    rig.send(AdminAction::CloseSettings).await;

    // No administration rows for a member above the user (grace holds Admins).
    let app = rig.show_members(&[GRACE, LINUS]).await;
    let above = admin_ids(&menus::user(&app, in_forked(GRACE)));
    assert!(
        above.iter().all(
            |id| id == MenuItemId::ROLES.as_str() || id == MenuItemId::ROLES_READ_ONLY.as_str()
        ),
        "rows for a member above: {above:?}"
    );
    assert!(
        !above
            .iter()
            .any(|id| id == MenuItemId::KICK_MEMBER.as_str())
    );
    let below = admin_ids(&menus::user(&app, in_forked(LINUS)));
    assert!(
        below
            .iter()
            .any(|id| id == MenuItemId::KICK_MEMBER.as_str())
    );

    // A forced request (no row offers it): Admins on linus, refused, reverted, explained.
    let roles_before = member_roles(&app, LINUS);
    assert!(!roles_before.contains(&ADMINS));
    rig.send(AdminAction::Member(MemberAction::ToggleRole {
        guild_id: FORKED,
        user_id: LINUS,
        role_id: ADMINS,
    }))
    .await;
    let app = rig
        .wait_for("the refusal", |app| app.admin.error.is_some())
        .await;
    assert_eq!(
        app.admin.error.as_deref(),
        Some("You don't have the permissions required to perform this action.")
    );
    assert_eq!(member_roles(&app, LINUS), roles_before, "reverted");
    let menu = menus::user(&app, in_forked(LINUS));
    let MenuItemKind::Submenu { items, .. } = &find(&menu, &MenuItemId::ROLES).kind else {
        panic!("Roles ▸ is a submenu");
    };
    let admins = items
        .iter()
        .find(|item| item.id.as_str() == format!("role-{ADMINS}"));
    assert!(
        admins.is_none_or(|item| matches!(
            item.kind,
            MenuItemKind::DisabledToggle { checked: false }
        )),
        "Admins shown unticked and disabled: {admins:?}"
    );
    rig.finish().await;
}
