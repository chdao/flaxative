//! "Import Discord template" end to end (#1533): the whole client on the in-process `DevServer`
//! (`fixtures/scenarios/dailyuse.toml`), driven only with what the views send. The lookup goes
//! to the devserver's copy of the template address through a recording wrapper around the
//! real HTTP client, so the test proves that exactly one address is asked for, once, and that
//! nothing else leaves through that client.
//!
//! - `flaxdemo`: preview, one `POST /guilds` carrying the template, the community opens with
//!   its categories, channels, overwrites and roles.
//! - `flaxrefused`: the server refuses; nothing is created and the modal says so.
//! - `flaxpartial`: the server builds half; the modal says what the community holds.
//! - `flaxslow`, a bad link: no community request leaves.

#![cfg(feature = "devserver")]

use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex};
use std::time::Duration;

use flaxative::{AppSnapshot, Config, Handle, Runtime};
use flaxative_core::invites::{AddGuildBody, add_guild};
use flaxative_core::{AddGuildAction, AddGuildStep, App, Auth, CoreEvent, UserAction};
use flaxative_platform::Paths;
use flaxative_platform::template::{HttpAnswer, HttpFailure, ReqwestTemplateHttp, TemplateHttp};
use fluxer_proto::{ChannelType, Snowflake};
use futures_util::future::BoxFuture;
use serde_json::Value;
use tokio::sync::mpsc;
use url::Url;

const STEP: Duration = Duration::from_secs(30);

/// The real client, with every address it is asked for written down.
#[derive(Default)]
struct Recording {
    real: ReqwestTemplateHttp,
    asked: Mutex<Vec<Url>>,
}

impl TemplateHttp for Recording {
    fn get(
        &self,
        url: Url,
        max_bytes: usize,
    ) -> BoxFuture<'static, Result<HttpAnswer, HttpFailure>> {
        self.asked.lock().expect("lock").push(url.clone());
        self.real.get(url, max_bytes)
    }
}

struct Rig {
    events: mpsc::Sender<CoreEvent>,
    handle: Handle,
    record_dir: PathBuf,
    http: Arc<Recording>,
}

impl Rig {
    fn start(home: &Path) -> Self {
        let record_dir = home.join("record");
        let config = Config {
            devserver: Some("dailyuse".to_owned()),
            record: Some(record_dir.clone()),
            ..Config::default()
        };
        let http = Arc::new(Recording::default());
        let (events, _applied, handle) = Runtime::new(config, Paths::under(home))
            .with_devserver_settings()
            .with_template_http(http.clone())
            .start();
        Self {
            events,
            handle,
            record_dir,
            http,
        }
    }

    async fn add(&self, action: AddGuildAction) {
        self.events
            .send(CoreEvent::User(UserAction::AddGuild(action)))
            .await
            .expect("the runtime is running");
    }

    async fn wait_for(&self, what: &str, condition: impl Fn(&App) -> bool) -> AppSnapshot {
        let mut snapshots = self.handle.snapshots();
        let snapshot = tokio::time::timeout(STEP, snapshots.wait_for(|app| condition(app)))
            .await
            .unwrap_or_else(|_| {
                let last = self.handle.snapshots().borrow().clone();
                panic!(
                    "timed out waiting for: {what}; the modal: {:?}",
                    add_guild(&last).modal
                )
            })
            .unwrap_or_else(|_| panic!("the runtime stopped while waiting for: {what}"));
        AppSnapshot::clone(&snapshot)
    }

    fn asked(&self) -> Vec<Url> {
        self.http.asked.lock().expect("lock").clone()
    }

    /// Every REST request `--record` wrote, as `METHOD path`. (`POST /guilds` itself is
    /// never recorded: `create_guild` bypasses the observer, the icon may be in it.)
    fn recorded(&self) -> Vec<String> {
        let text = std::fs::read_to_string(self.record_dir.join(flaxative::record::REST_FILE))
            .unwrap_or_default();
        text.lines()
            .filter_map(|line| serde_json::from_str::<Value>(line).ok())
            .map(|e| {
                format!(
                    "{} {}",
                    e["method"].as_str().unwrap_or_default(),
                    e["path"].as_str().unwrap_or_default()
                )
            })
            .collect()
    }

    /// Opens the import, types `link` and presses "Next".
    async fn look_up(&self, link: &str) {
        self.add(AddGuildAction::Open(AddGuildStep::Import)).await;
        self.add(AddGuildAction::SetTemplateLink(link.to_owned()))
            .await;
        self.add(AddGuildAction::FetchTemplate).await;
    }
}

fn preview(app: &App) -> Option<Box<flaxative_core::invites::ImportPreview>> {
    match add_guild(app).modal?.body {
        AddGuildBody::ImportPreview(preview) => Some(preview),
        _ => None,
    }
}

/// `fluxer_devserver::PARTIAL_NAME`: the source name the devserver builds only in part.
fn fluxer_devserver_partial_name() -> &'static str {
    "Partly built by the devserver"
}

async fn logged_in(rig: &Rig) -> Vec<Snowflake> {
    let app = rig
        .wait_for("login and READY", |app| {
            matches!(app.session.auth, Auth::LoggedIn { .. }) && !app.guilds.by_id.is_empty()
        })
        .await;
    app.guilds.by_id.keys().copied().collect()
}

#[tokio::test(flavor = "multi_thread")]
async fn a_template_becomes_a_community() {
    let dir = tempfile::tempdir().expect("a temporary home");
    let rig = Rig::start(dir.path());
    let before = logged_in(&rig).await;

    // A link that is not a template's: nothing leaves.
    rig.look_up("https://evil.example/flaxdemo").await;
    rig.wait_for("the refusal", |app| {
        matches!(
            add_guild(app).modal.map(|m| m.body),
            Some(AddGuildBody::ImportLink { error: Some(_), .. })
        )
    })
    .await;
    assert!(rig.asked().is_empty(), "no lookup for a refused link");

    // The demo: one lookup of its address, then the preview.
    rig.add(AddGuildAction::SetTemplateLink(
        "https://discord.new/flaxdemo".to_owned(),
    ))
    .await;
    rig.add(AddGuildAction::FetchTemplate).await;
    let app = rig
        .wait_for("the preview", |app| preview(app).is_some())
        .await;
    let shown = preview(&app).expect("preview");
    assert_eq!(shown.template_name, "Study Group");
    assert_eq!(shown.channels.len(), 11);
    let asked = rig.asked();
    assert_eq!(asked.len(), 1, "{asked:?}");
    assert_eq!(asked[0].host_str(), Some("127.0.0.1"));
    assert_eq!(asked[0].path(), "/_templates/flaxdemo");
    assert_eq!(asked[0].query(), None);

    rig.add(AddGuildAction::SetName("Study club".to_owned()))
        .await;
    rig.add(AddGuildAction::Create).await;
    let app = rig
        .wait_for("the new community open", |app| {
            app.ui
                .selected_guild
                .is_some_and(|guild| !before.contains(&guild))
                && add_guild(app).modal.is_none()
        })
        .await;
    assert_eq!(rig.asked().len(), 1, "no other lookup");

    let guild = app.ui.selected_guild.expect("selected");
    assert_eq!(app.guilds.by_id[&guild].guild.name, "Study club");
    // One request built it all: no channel, role or overwrite was made one by one.
    for request in rig.recorded() {
        assert!(
            !request.contains(&format!("/guilds/{guild}/")),
            "no request after POST /guilds: {request}"
        );
    }
    let record = &app.guilds.by_id[&guild];
    let role_names: Vec<&str> = record.roles.values().map(|r| r.name.as_str()).collect();
    for name in ["@everyone", "Member", "Tutor", "Moderator"] {
        assert!(role_names.contains(&name), "{name} in {role_names:?}");
    }
    let channels: Vec<_> = app
        .channels
        .by_id
        .values()
        .filter(|channel| channel.guild_id == Some(guild))
        .collect();
    assert_eq!(channels.len(), 11);
    let named = |name: &str| {
        channels
            .iter()
            .find(|channel| channel.name.as_deref() == Some(name))
            .unwrap_or_else(|| panic!("#{name}"))
    };
    assert_eq!(named("Lecture hall").r#type, ChannelType::GuildVoice);
    assert_eq!(named("homework-help").r#type, ChannelType::GuildForum);
    assert_eq!(named("general").rate_limit_per_user, Some(5));
    let staff = named("Staff").id;
    let log = named("mod-log");
    assert_eq!(log.parent_id, Some(staff));
    assert_eq!(
        log.permission_overwrites.len(),
        2,
        "the member overwrite is not sent"
    );
    assert_eq!(app.ui.selected_channel, Some(named("announcements").id));
}

#[tokio::test(flavor = "multi_thread")]
async fn a_refused_or_partial_import_says_what_exists() {
    let dir = tempfile::tempdir().expect("a temporary home");
    let rig = Rig::start(dir.path());
    let before = logged_in(&rig).await;

    rig.look_up("flaxrefused").await;
    rig.wait_for("the preview", |app| preview(app).is_some())
        .await;
    rig.add(AddGuildAction::Create).await;
    let app = rig
        .wait_for("the refusal", |app| {
            preview(app).is_some_and(|p| p.outcome.is_some())
        })
        .await;
    let outcome = preview(&app).and_then(|p| p.outcome).expect("outcome");
    assert!(outcome.contains("Nothing was created"), "{outcome}");
    assert_eq!(
        app.guilds.by_id.len(),
        before.len(),
        "no community was made"
    );

    rig.add(AddGuildAction::Close).await;
    rig.wait_for("the modal closed", |app| add_guild(app).modal.is_none())
        .await;
    rig.look_up("flaxpartial").await;
    rig.wait_for("the preview", |app| {
        preview(app).is_some_and(|p| p.name == fluxer_devserver_partial_name())
    })
    .await;
    rig.add(AddGuildAction::Create).await;
    let app = rig
        .wait_for("the partial outcome", |app| {
            preview(app).is_some_and(|p| p.open_created.is_some())
        })
        .await;
    let outcome = preview(&app).and_then(|p| p.outcome).expect("outcome");
    assert!(outcome.contains("5 of 11 channels"), "{outcome}");
    rig.add(AddGuildAction::OpenCreated).await;
    rig.wait_for("the partial community open", |app| {
        app.ui
            .selected_guild
            .is_some_and(|guild| !before.contains(&guild))
            && add_guild(app).modal.is_none()
    })
    .await;

    // A rate-limited lookup: the reason, and no community request.
    let communities = rig.handle.snapshots().borrow().guilds.by_id.len();
    rig.look_up("flaxslow").await;
    let app = rig
        .wait_for("the rate limit", |app| {
            matches!(
                add_guild(app).modal.map(|m| m.body),
                Some(AddGuildBody::ImportLink { error: Some(_), .. })
            )
        })
        .await;
    let Some(AddGuildBody::ImportLink { error, .. }) = add_guild(&app).modal.map(|m| m.body) else {
        unreachable!()
    };
    assert!(error.expect("error").contains("limiting template lookups"));
    assert_eq!(app.guilds.by_id.len(), communities);
    for url in rig.asked() {
        assert_eq!(url.host_str(), Some("127.0.0.1"), "{url}");
        assert!(url.path().starts_with("/_templates/"), "{url}");
    }
}

#[tokio::test(flavor = "multi_thread")]
async fn powerful_permissions_are_removed_from_everyone_by_default() {
    let dir = tempfile::tempdir().expect("a temporary home");
    let rig = Rig::start(dir.path());
    let before = logged_in(&rig).await;
    rig.look_up("flaxdanger").await;
    let app = rig
        .wait_for("the preview with its warning", |app| {
            preview(app).is_some_and(|p| p.warning.is_some())
        })
        .await;
    let warning = preview(&app).and_then(|p| p.warning).expect("warning");
    assert!(warning.strip, "on by default");
    rig.add(AddGuildAction::Create).await;
    let app = rig
        .wait_for("the new community open", |app| {
            app.ui
                .selected_guild
                .is_some_and(|guild| !before.contains(&guild))
                && add_guild(app).modal.is_none()
        })
        .await;
    let guild = app.ui.selected_guild.expect("selected");
    let record = &app.guilds.by_id[&guild];
    let everyone = &record.roles[&guild];
    assert!(
        !everyone
            .permissions
            .contains(fluxer_proto::Permissions::ADMINISTRATOR),
        "@everyone is no administrator"
    );
    assert!(
        !everyone
            .permissions
            .contains(fluxer_proto::Permissions::MANAGE_ROLES)
    );
    let moderator = record
        .roles
        .values()
        .find(|role| role.name == "Moderator")
        .expect("Moderator");
    assert!(
        moderator
            .permissions
            .contains(fluxer_proto::Permissions::ADMINISTRATOR),
        "other roles keep theirs"
    );
}
