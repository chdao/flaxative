//! Message retention acceptance (#1589): the whole client, end to end, on the in-process
//! `DevServer` playing `fixtures/scenarios/message_retention.toml` (server administration on a
//! server that deletes old messages and says so), driven only with what the views send — the
//! Overview forms' `FieldEdit::MessageRetention` and "Save changes" — and checked on the
//! published snapshots (what the views render) and on the requests the devserver accepted.
//!
//! 1. `community_and_channel_retention`: community settings → Overview, "Message retention"
//!    set to 1 week, "Delete old messages?" answered, saved (the PATCH carries that field
//!    alone); #general's Overview then offers "Use community setting (1 week)" first; "Off" saves
//!    `0` without asking, "Use community setting" asks again (retention back on) and saves
//!    `null`; the forum #ideas saves 1 year without asking (longer than the community's); each
//!    answer and `CHANNEL_UPDATE` reaches the store.
//! 2. `hidden_on_a_server_without_it`: on `serveradmin` (no capability) neither Overview has the
//!    dropdown.

#![cfg(feature = "devserver")]

use std::time::{Duration, Instant};

use flaxative::{AppSnapshot, Config, Handle, Runtime, VoiceBackend};
use flaxative_audio::NullHost;
use flaxative_core::admin::channel::{ChannelPage, ChannelTab};
use flaxative_core::admin::guild::{GuildPage, GuildTab};
use flaxative_core::admin::retention::RetentionModel;
use flaxative_core::admin::{AdminAction, FieldEdit, FormAction};
use flaxative_core::chat::Confirm;
use flaxative_core::{App, Auth, CoreEvent, UserAction};
use flaxative_platform::Paths;
use flaxative_voice::FakeRoom;
use fluxer_devserver::RecordedRequest;
use fluxer_proto::Snowflake;
use serde_json::json;
use tokio::sync::mpsc;

const FORKED: Snowflake = Snowflake(1_554_245_914_976_059_392);
const GENERAL: Snowflake = Snowflake(1_554_245_923_565_993_984);
const IDEAS: Snowflake = Snowflake(1_554_245_923_565_993_991);
const WEEK: u32 = 604_800;
const YEAR: u32 = 31_536_000;
const STEP: Duration = Duration::from_secs(30);

struct Rig {
    events: mpsc::Sender<CoreEvent>,
    handle: Handle,
    _dir: tempfile::TempDir,
}

impl Rig {
    fn start(scenario: &str) -> Rig {
        let dir = tempfile::tempdir().expect("temp dir");
        let (room, _room_control) = FakeRoom::new();
        let (host, audio) = NullHost::new();
        let config = Config {
            devserver: Some(scenario.to_owned()),
            ..Config::default()
        };
        let (events, _applied, handle) =
            Runtime::new(config, Paths::under(&dir.path().join("home")))
                .with_voice_backend(VoiceBackend::paced_null(room, host, audio))
                .start();
        Rig {
            events,
            handle,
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

    async fn send(&self, action: AdminAction) {
        self.events
            .send(CoreEvent::User(UserAction::Admin(action)))
            .await
            .expect("the runtime is running");
    }

    async fn edit(&self, edit: FieldEdit) {
        self.send(AdminAction::Form(FormAction::Edit(edit))).await;
    }

    async fn logged_in(&self) -> AppSnapshot {
        self.wait_for("login and READY", |app| {
            matches!(app.session.auth, Auth::LoggedIn { .. })
                && app.guilds.by_id.contains_key(&FORKED)
        })
        .await
    }

    fn recorded(&self) -> Vec<RecordedRequest> {
        self.handle
            .admin_script()
            .expect("the devserver runs")
            .recorded()
    }

    /// The new `PATCH`es of `path` (after `/api/v1`) since `before`, once there is one.
    async fn patches(&self, before: usize, path: &str) -> Vec<RecordedRequest> {
        let path = format!("/api/v1{path}");
        let deadline = Instant::now() + STEP;
        loop {
            let found: Vec<RecordedRequest> = self.recorded()[before..]
                .iter()
                .filter(|request| request.method == "PATCH" && request.path == path)
                .cloned()
                .collect();
            if !found.is_empty() {
                return found;
            }
            assert!(Instant::now() < deadline, "no PATCH {path}");
            tokio::time::sleep(Duration::from_millis(25)).await;
        }
    }

    async fn open_overview(&self) {
        self.send(AdminAction::OpenGuildSettings {
            guild_id: FORKED,
            tab: Some(GuildTab::Overview),
        })
        .await;
        self.wait_for("community settings open", |app| {
            app.admin
                .guild_settings
                .as_ref()
                .is_some_and(|settings| settings.tab == GuildTab::Overview)
        })
        .await;
    }

    async fn open_channel(&self, channel_id: Snowflake) {
        self.send(AdminAction::OpenChannelSettings {
            channel_id,
            tab: Some(ChannelTab::Overview),
        })
        .await;
        self.wait_for("channel settings open", |app| {
            app.admin
                .channel_settings
                .as_ref()
                .is_some_and(|settings| settings.channel_id == channel_id)
        })
        .await;
    }

    /// Saves the open channel's Overview with `pick` and waits for the channel to hold
    /// `stored`; returns the PATCH body.
    /// "Save changes"; when `asks`, the store asks "Delete old messages?" first (nothing is
    /// sent yet) and its "Delete old messages" sends the save.
    async fn save(&self, asks: Option<u32>) {
        let before = self.recorded().len();
        self.send(AdminAction::Form(FormAction::Save)).await;
        let Some(seconds) = asks else {
            return;
        };
        self.wait_for("the confirm", |app| {
            app.chat.confirm == Some(Confirm::MessageRetention { seconds })
        })
        .await;
        assert_eq!(
            self.recorded().len(),
            before,
            "nothing sent before the confirm"
        );
        self.send(AdminAction::ConfirmRetention).await;
    }

    async fn save_channel(
        &self,
        channel_id: Snowflake,
        pick: Option<u32>,
        stored: Option<u32>,
        asks: Option<u32>,
    ) -> serde_json::Value {
        self.edit(FieldEdit::MessageRetention(pick)).await;
        self.wait_for("the channel overview dirty", |app| {
            app.admin
                .channel_settings
                .as_ref()
                .is_some_and(|settings| settings.overview.dirty())
        })
        .await;
        let before = self.recorded().len();
        self.save(asks).await;
        self.wait_for("the channel saved", |app| {
            app.channels
                .by_id
                .get(&channel_id)
                .is_some_and(|channel| channel.message_retention_seconds == stored)
                && app
                    .admin
                    .channel_settings
                    .as_ref()
                    .is_some_and(|settings| !settings.overview.dirty())
        })
        .await;
        let patches = self
            .patches(before, &format!("/channels/{channel_id}"))
            .await;
        assert_eq!(patches.len(), 1, "one save");
        patches[0].body.clone()
    }
}

fn guild_retention(app: &App) -> Option<RetentionModel> {
    let model = flaxative_core::admin::guild::settings_model(app)?;
    let GuildPage::Overview(page) = model.page else {
        return None;
    };
    page.message_retention
}

fn channel_retention(app: &App) -> Option<RetentionModel> {
    let model = flaxative_core::admin::channel::settings_model(app)?;
    let ChannelPage::Overview(page) = model.page else {
        return None;
    };
    page.message_retention
}

#[tokio::test(flavor = "multi_thread")]
async fn community_and_channel_retention() {
    let rig = Rig::start("message_retention");
    let app = rig.logged_in().await;
    assert!(app.session.message_retention, "discovery says so");
    assert_eq!(
        app.guilds.by_id[&FORKED].guild.message_retention_seconds,
        None
    );

    // The community: off, then 1 week.
    rig.open_overview().await;
    let app = rig
        .wait_for("the dropdown", |app| guild_retention(app).is_some())
        .await;
    assert_eq!(guild_retention(&app).expect("shown").value, None);
    rig.edit(FieldEdit::MessageRetention(Some(WEEK))).await;
    rig.wait_for("the overview dirty", |app| {
        app.admin
            .guild_settings
            .as_ref()
            .is_some_and(|settings| settings.overview.dirty())
    })
    .await;
    let before = rig.recorded().len();
    rig.save(Some(WEEK)).await;
    let app = rig
        .wait_for("the community saved", |app| {
            app.guilds.by_id[&FORKED].guild.message_retention_seconds == Some(WEEK)
                && app
                    .admin
                    .guild_settings
                    .as_ref()
                    .is_some_and(|settings| !settings.overview.dirty())
        })
        .await;
    let patches = rig.patches(before, &format!("/guilds/{FORKED}")).await;
    assert_eq!(patches.len(), 1);
    assert_eq!(
        patches[0].body,
        json!({"message_retention_seconds": WEEK}),
        "only the changed field"
    );
    assert_eq!(guild_retention(&app).expect("shown").value, Some(WEEK));
    rig.send(AdminAction::CloseSettings).await;

    // #general: the community's first, then off (0), then the community's again (null).
    rig.open_channel(GENERAL).await;
    let app = rig
        .wait_for("the channel dropdown", |app| {
            channel_retention(app).is_some()
        })
        .await;
    let model = channel_retention(&app).expect("shown");
    assert_eq!(model.value, None);
    assert_eq!(model.choices[0].label, "Use community setting (1 week)");
    let body = rig.save_channel(GENERAL, Some(0), Some(0), None).await;
    assert_eq!(body, json!({"message_retention_seconds": 0}));
    let body = rig.save_channel(GENERAL, None, None, Some(WEEK)).await;
    assert_eq!(body, json!({"message_retention_seconds": null}));
    rig.send(AdminAction::CloseSettings).await;

    // The forum #ideas: 1 year.
    rig.open_channel(IDEAS).await;
    rig.wait_for("the forum's dropdown", |app| {
        channel_retention(app).is_some()
    })
    .await;
    let body = rig.save_channel(IDEAS, Some(YEAR), Some(YEAR), None).await;
    assert_eq!(body, json!({"message_retention_seconds": YEAR}));
    rig.handle.shutdown().await;
}

#[tokio::test(flavor = "multi_thread")]
async fn hidden_on_a_server_without_it() {
    let rig = Rig::start("serveradmin");
    let app = rig.logged_in().await;
    assert!(!app.session.message_retention);
    rig.open_overview().await;
    let app = rig
        .wait_for("the overview", |app| {
            flaxative_core::admin::guild::settings_model(app).is_some()
        })
        .await;
    assert_eq!(guild_retention(&app), None);
    rig.send(AdminAction::CloseSettings).await;
    rig.open_channel(GENERAL).await;
    let app = rig
        .wait_for("the channel overview", |app| {
            flaxative_core::admin::channel::settings_model(app).is_some()
        })
        .await;
    assert_eq!(channel_retention(&app), None);
    rig.handle.shutdown().await;
}
