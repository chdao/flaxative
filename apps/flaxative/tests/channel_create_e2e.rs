//! Creating a channel end to end (#663): the whole client on the in-process `DevServer`
//! playing `fixtures/scenarios/dailyuse.toml`, driven only with what the views send (the
//! rows of the core's menus, the create modal's actions), checked on the published
//! snapshots, on the request the client sent (`--record`'s `rest.jsonl`) and on the
//! dispatches the devserver answered with (`gateway.jsonl`).
//!
//! The user creates a community (its owner, so with `MANAGE_CHANNELS`), then from the
//! channel list's menu creates "Board Games" under its "Text channels" category: the
//! request carries the name as typed, the channel arrives by `CHANNEL_CREATE` with the
//! server's name (`board-games`) and the client opens it. A category from the guild menu
//! follows. In "Forked", where the user only moderates voice, the menus offer neither.

#![cfg(feature = "devserver")]

use std::path::{Path, PathBuf};
use std::time::Duration;

use flaxative::{AppSnapshot, Config, Handle, Runtime};
use flaxative_core::channel_create::create_modal;
use flaxative_core::menus::{self, MenuItemKind, MenuModel};
use flaxative_core::{
    AddGuildAction, AddGuildStep, App, Auth, ChannelCreateAction, CoreEvent, UserAction,
};
use flaxative_platform::Paths;
use fluxer_proto::{ChannelType, Snowflake};
use serde_json::Value;
use tokio::sync::mpsc;

/// "Forked", where the user may not manage channels.
const FORKED: Snowflake = Snowflake(1_554_245_914_976_059_392);
const STEP: Duration = Duration::from_secs(30);

struct Rig {
    events: mpsc::Sender<CoreEvent>,
    handle: Handle,
    record_dir: PathBuf,
}

impl Rig {
    fn start(home: &Path, record_dir: PathBuf) -> Self {
        let config = Config {
            devserver: Some("dailyuse".to_owned()),
            record: Some(record_dir.clone()),
            ..Config::default()
        };
        let (events, _applied, handle) = Runtime::new(config, Paths::under(home))
            .with_devserver_settings()
            .start();
        Self {
            events,
            handle,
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
        let mut snapshots = self.handle.snapshots();
        let snapshot = tokio::time::timeout(STEP, snapshots.wait_for(|app| condition(app)))
            .await
            .unwrap_or_else(|_| panic!("timed out waiting for: {what}"))
            .unwrap_or_else(|_| panic!("the runtime stopped while waiting for: {what}"));
        AppSnapshot::clone(&snapshot)
    }

    /// "Clicks" the row `id` of `menu`: sends what the row sends.
    async fn click(&self, menu: &MenuModel, id: &str) {
        let item = menu
            .groups
            .iter()
            .flatten()
            .find(|item| item.id.as_str() == id)
            .unwrap_or_else(|| panic!("no row {id} in the menu"));
        let MenuItemKind::Action(action) = &item.kind else {
            panic!("{id} is not an action row");
        };
        self.act(action.clone()).await;
    }

    async fn create(&self, action: ChannelCreateAction) {
        self.act(UserAction::ChannelCreate(action)).await;
    }

    /// Waits for a recorded exchange of `method` whose path ends with `suffix`.
    async fn request(&self, what: &str, method: &str, suffix: &str) -> Value {
        let deadline = tokio::time::Instant::now() + STEP;
        loop {
            if let Some(found) = jsonl(&self.record_dir.join(flaxative::record::REST_FILE))
                .into_iter()
                .rfind(|exchange| {
                    exchange["method"] == method
                        && exchange["path"]
                            .as_str()
                            .is_some_and(|path| path.ends_with(suffix))
                })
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

    /// Waits for a received dispatch `name` that `matches`.
    async fn dispatch(&self, what: &str, name: &str, matches: impl Fn(&Value) -> bool) -> Value {
        let deadline = tokio::time::Instant::now() + STEP;
        loop {
            if let Some(found) = jsonl(&self.record_dir.join(flaxative::record::GATEWAY_FILE))
                .into_iter()
                .filter(|line| {
                    line["dir"] == "recv" && line["frame"]["op"] == 0 && line["frame"]["t"] == name
                })
                .map(|line| line["frame"]["d"].clone())
                .rfind(|d| matches(d))
            {
                return found;
            }
            assert!(
                tokio::time::Instant::now() < deadline,
                "timed out waiting for the dispatch: {what}"
            );
            tokio::time::sleep(Duration::from_millis(20)).await;
        }
    }
}

fn jsonl(path: &Path) -> Vec<Value> {
    let Ok(text) = std::fs::read_to_string(path) else {
        return Vec::new();
    };
    text.lines()
        .filter_map(|line| serde_json::from_str::<Value>(line).ok())
        .collect()
}

fn ids(menu: &MenuModel) -> Vec<&str> {
    menu.groups
        .iter()
        .flatten()
        .map(|item| item.id.as_str())
        .collect()
}

#[tokio::test(flavor = "multi_thread")]
async fn create_channel_arrives_by_channel_create_and_opens() {
    let dir = tempfile::tempdir().expect("a temporary home");
    let rig = Rig::start(dir.path(), dir.path().join("record"));
    let app = rig
        .wait_for("login and READY", |app| {
            matches!(app.session.auth, Auth::LoggedIn { .. })
                && app.guilds.by_id.contains_key(&FORKED)
        })
        .await;
    // Forked: no `MANAGE_CHANNELS`, no create rows.
    assert!(!ids(&menus::guild(&app, FORKED)).contains(&"create-channel"));
    assert!(!ids(&menus::channel_list(&app, FORKED)).contains(&"create-category"));

    // A community of the user's own.
    let before: Vec<Snowflake> = app.guilds.by_id.keys().copied().collect();
    rig.act(UserAction::AddGuild(AddGuildAction::Open(
        AddGuildStep::Create,
    )))
    .await;
    rig.act(UserAction::AddGuild(AddGuildAction::SetName(
        "Channel club".to_owned(),
    )))
    .await;
    rig.act(UserAction::AddGuild(AddGuildAction::Create)).await;
    let app = rig
        .wait_for("the new community open", |app| {
            app.ui
                .selected_guild
                .is_some_and(|guild| !before.contains(&guild))
                && app.ui.selected_channel.is_some()
        })
        .await;
    let guild = app.ui.selected_guild.expect("selected");
    let text_channels = app
        .channels
        .by_id
        .values()
        .find(|channel| {
            channel.guild_id == Some(guild) && channel.name.as_deref() == Some("Text channels")
        })
        .map(|channel| channel.id)
        .expect("the Text channels category");
    let system = app.ui.selected_channel;

    // The channel list's menu: "Create channel" opens the modal at the top level; the
    // category's "+" (as the sidebar sends it) under "Text channels".
    rig.click(&menus::channel_list(&app, guild), "create-channel")
        .await;
    rig.wait_for("the create modal", |app| create_modal(app).is_some())
        .await;
    rig.create(ChannelCreateAction::Close).await;
    rig.create(ChannelCreateAction::Open {
        guild_id: guild,
        parent_id: Some(text_channels),
    })
    .await;
    rig.create(ChannelCreateAction::SetName("Board Games".to_owned()))
        .await;
    rig.create(ChannelCreateAction::Submit).await;

    let exchange = rig
        .request(
            "POST /guilds/{id}/channels",
            "POST",
            &format!("/guilds/{guild}/channels"),
        )
        .await;
    let sent = &exchange["request"];
    assert_eq!(sent["name"], "Board Games", "{exchange}");
    assert_eq!(sent["type"], 0, "{exchange}");
    assert_eq!(sent["parent_id"], text_channels.to_string(), "{exchange}");
    let created = rig
        .dispatch("CHANNEL_CREATE of board-games", "CHANNEL_CREATE", |d| {
            d["name"] == "board-games"
        })
        .await;
    let id: Snowflake = created["id"]
        .as_str()
        .and_then(|id| id.parse().ok())
        .map(Snowflake)
        .expect("an id");
    let app = rig
        .wait_for("the new channel open", |app| {
            app.ui.selected_channel == Some(id) && create_modal(app).is_none()
        })
        .await;
    assert_ne!(Some(id), system);
    let channel = &app.channels.by_id[&id];
    assert_eq!(channel.name.as_deref(), Some("board-games"));
    assert_eq!(channel.r#type, ChannelType::GuildText);
    assert_eq!(channel.parent_id, Some(text_channels));
    assert_eq!(app.ui.selected_guild, Some(guild));

    // A category from the guild menu: created, not opened.
    rig.click(&menus::guild(&app, guild), "create-category")
        .await;
    rig.create(ChannelCreateAction::SetName("Games".to_owned()))
        .await;
    rig.create(ChannelCreateAction::Submit).await;
    let category = rig
        .dispatch("CHANNEL_CREATE of Games", "CHANNEL_CREATE", |d| {
            d["name"] == "Games"
        })
        .await;
    assert_eq!(category["type"], 4);
    let app = rig
        .wait_for("the category in the store, the modal closed", |app| {
            create_modal(app).is_none()
                && app.channels.by_id.values().any(|channel| {
                    channel.guild_id == Some(guild)
                        && channel.r#type == ChannelType::GuildCategory
                        && channel.name.as_deref() == Some("Games")
                })
        })
        .await;
    assert_eq!(app.ui.selected_channel, Some(id));
}
