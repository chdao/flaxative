//! Profile editing acceptance (Profile plan, Task 12; spec §2, §11): the whole client, end to
//! end, on the in-process `DevServer` playing `fixtures/scenarios/profile.toml` (and
//! `profile_restricted.toml`, the same account without the grants), in-process, with a fake
//! open dialog and real files in a temporary directory: no window, no account, no display.
//!
//! The settings screen is driven as the window drives it: every click is a
//! `flaxative_ui::screens::settings::Message` that goes through `apply_local` and `update_with`,
//! and what they ask of the shell is carried out here as `flaxative_ui::app` does (the open
//! dialog and `LocalFiles::describe` for "Change avatar", the read of the picked file, the
//! naming of the cropped PNG with `LocalFiles::keep_pasted`); after every step the screen's
//! `sync` takes the latest snapshot. The rest of the window is read through its models
//! (`screens::main::model`, `screens::main::messages::model`, the profile popout's and the
//! page's selectors). What the server took is read from the devserver's own routes and from
//! the session's `--record` output.
//!
//! 1. `profile_editing_end_to_end` (`profile`): the own popout's "Edit profile" → the form
//!    holds the scenario's values, the own profile fetched once, nothing sent → typing (the
//!    bar, still nothing sent) → another tab, the close button and Escape refused, the flash
//!    counter up by three → Reset → a cropped PNG avatar, the accent colour, the preview →
//!    Save (one request with exactly the changed members) and what follows it everywhere → a
//!    GIF (no crop, bytes untouched, `a_`) → "Remove avatar" → a banner → the account's other
//!    session while clean and while dirty → another member's new look → a file over the
//!    limit and a text file named `.png` → `avatar_changes_allowed` exhausted → "Change
//!    username" (refused while dirty; a taken name; the identity check, wrong then right
//!    password; a free name) → a mention-preference write and a save in flight together →
//!    log out with a dirty draft → log in again.
//! 2. `without_the_grants` (`profile_restricted`): the banner row is the sentence and offers
//!    no dialog; a GIF avatar is refused before any request.
//!
//! Both tests capture the log of the whole process (one subscriber for this binary) and read
//! their recording: neither holds a bio, a display-name draft, a picked file's name or path,
//! a base64 run or a password. Texts the server stores are recorded as any text is (spec
//! §10.4), so the recording is checked for the rest. What only the real instance can show is
//! Charles's checklist, `docs/acceptance/profile.md`.

#![cfg(feature = "devserver")]

use std::collections::VecDeque;
use std::io::{self, Write};
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex, OnceLock};
use std::time::Duration;

use flaxative::desktop_rt::Desktop;
use flaxative::record::REST_FILE;
use flaxative::{AppSnapshot, Config, Handle, Runtime, VoiceBackend};
use flaxative_audio::NullHost;
use flaxative_core::admin::form::ImageValue;
use flaxative_core::admin::{SudoAction, SudoAnswer};
use flaxative_core::event::SettingsTab;
use flaxative_core::media_urls::Avatar;
use flaxative_core::profile_edit::images::{
    ANIMATED_AVATARS_NOT_AVAILABLE, ANIMATED_AVATARS_NOT_AVAILABLE_MESSAGE, BANNERS_NOT_ENABLED,
};
use flaxative_core::profile_edit::username::USERNAME_UPDATED;
use flaxative_core::profile_edit::{ImageNotice, ImageSlot, PROFILE_UPDATED, ProfileDraft};
use flaxative_core::profiles::{ProfileAnchor, ProfileKey};
use flaxative_core::selectors::profile::{self as popout, ProfileAction as PopoutAction};
use flaxative_core::selectors::profile_edit as selectors;
use flaxative_core::shell::ShellAction;
use flaxative_core::shell::notif_prefs::{MentionPreference, NotificationPrefsAction};
use flaxative_core::{AdminAction, App, Auth, CoreEvent, UserAction};
use flaxative_platform::Paths;
use flaxative_platform::files::SoundFiles;
use flaxative_ui::files::{Dialogs, LocalFiles, PickedFile, SaveTarget, SoundFileReader};
use flaxative_ui::screens::main::dms::group_settings::Message as CropStep;
use flaxative_ui::screens::main::messages;
use flaxative_ui::screens::settings::{self, Message as Screen, Outcome, profile, username_modal};
use flaxative_voice::FakeRoom;
use fluxer_api::ApiClient;
use fluxer_devserver::images::{Kind, encode, frames};
use fluxer_devserver::{DEMO_LOGIN, DEMO_PASSWORD, ProfileScript};
use fluxer_proto::{Snowflake, UserPrivate};
use iced::futures::future::BoxFuture;
use secrecy::SecretString;
use serde_json::Value;
use tokio::sync::mpsc;
use uuid::Uuid;

/// The signed-in user (charlie).
const ME: Snowflake = Snowflake(1_554_240_000_000_000_001);
/// ada, whose new look `ada-new-look` plays.
const ADA: Snowflake = Snowflake(1_554_240_000_000_000_002);
const FORKED: Snowflake = Snowflake(1_554_245_914_976_059_392);
const GENERAL: Snowflake = Snowflake(1_554_245_923_565_993_984);
const STEP: Duration = Duration::from_secs(30);

/// Marks no log line and no recording may hold.
const BIO: &str = "BIO-MARK-31c9 writes a native client.";
const NAME: &str = "NAME-MARK-77ae";
const FILE_MARK: &str = "FILE-MARK-5d02";
const WRONG_PASSWORD: &str = "WRONG-PASSWORD-MARK-0b4f";

/// Everything the process logs, at every level, from every thread.
fn logs() -> &'static Arc<Mutex<Vec<u8>>> {
    static LOGS: OnceLock<Arc<Mutex<Vec<u8>>>> = OnceLock::new();
    LOGS.get_or_init(|| {
        let logs: Arc<Mutex<Vec<u8>>> = Arc::default();
        let writer = {
            let logs = Arc::clone(&logs);
            move || Capture(Arc::clone(&logs))
        };
        let subscriber = tracing_subscriber::fmt()
            .with_env_filter("trace,hyper=info,h2=info,rustls=info,reqwest=info")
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
        self.0.lock().unwrap().extend_from_slice(buf);
        Ok(buf.len())
    }

    fn flush(&mut self) -> io::Result<()> {
        Ok(())
    }
}

/// The open dialog: answers each "Change avatar" or "Change banner" with the next file put
/// in its queue, as `RfdDialogs` names a picked file; nothing when the queue is empty.
#[derive(Default)]
struct FakeDialogs {
    queue: Mutex<VecDeque<PathBuf>>,
    asked: Mutex<usize>,
}

impl Dialogs for FakeDialogs {
    fn pick_files(&self, _multiple: bool) -> BoxFuture<'static, Vec<PickedFile>> {
        *self.asked.lock().unwrap() += 1;
        let picked = self.queue.lock().unwrap().pop_front().map(|path| {
            let size = std::fs::metadata(&path).map_or(0, |meta| meta.len());
            PickedFile {
                name: path
                    .file_name()
                    .map(|name| name.to_string_lossy().into_owned())
                    .unwrap_or_default(),
                path,
                size,
                content_type: "application/octet-stream".to_owned(),
            }
        });
        Box::pin(async move { picked.into_iter().collect() })
    }

    fn save_file(&self, _suggested: String) -> BoxFuture<'static, SaveTarget> {
        Box::pin(async { SaveTarget::Cancelled })
    }
}

/// The whole runtime on a profile scenario, recording into its temporary directory, with the
/// settings screen's own state as the window keeps it.
struct Rig {
    events: mpsc::Sender<CoreEvent>,
    handle: Handle,
    dir: tempfile::TempDir,
    desktop: Desktop,
    dialogs: Arc<FakeDialogs>,
    reader: SoundFiles,
    screen: settings::State,
    /// The `FetchProfile`s the screen asked for.
    fetches: usize,
    /// The last cropped avatar the screen handed over to be named.
    cropped: Option<Arc<Vec<u8>>>,
}

impl Rig {
    async fn start(scenario: &str) -> Rig {
        logs();
        let dir = tempfile::tempdir().expect("temp dir");
        let (room, _room_control) = FakeRoom::new();
        let (host, audio) = NullHost::new();
        let dialogs = Arc::new(FakeDialogs::default());
        let desktop = Desktop::new().with_dialogs(Arc::clone(&dialogs) as Arc<dyn Dialogs>);
        let config = Config {
            devserver: Some(scenario.to_owned()),
            record: Some(dir.path().join("record")),
            ..Config::default()
        };
        let (events, _applied, handle) =
            Runtime::new(config, Paths::under(&dir.path().join("home")))
                .with_voice_backend(VoiceBackend::paced_null(room, host, audio))
                .with_desktop(desktop.clone())
                .start();
        let mut rig = Rig {
            events,
            handle,
            dir,
            desktop,
            dialogs,
            reader: SoundFiles::new(),
            screen: settings::State::default(),
            fetches: 0,
            cropped: None,
        };
        rig.logged_in().await;
        rig
    }

    async fn logged_in(&mut self) -> AppSnapshot {
        self.wait_for("login and READY", |app| {
            matches!(app.session.auth, Auth::LoggedIn { .. }) && app.session.user().is_some()
        })
        .await
    }

    async fn wait_for(&mut self, what: &str, condition: impl Fn(&App) -> bool) -> AppSnapshot {
        let mut snapshots = self.handle.snapshots();
        let snapshot = tokio::time::timeout(STEP, snapshots.wait_for(|app| condition(app)))
            .await
            .unwrap_or_else(|_| panic!("timed out waiting for: {what}"))
            .unwrap_or_else(|_| panic!("the runtime stopped while waiting for: {what}"));
        let snapshot = AppSnapshot::clone(&snapshot);
        self.sync(&snapshot).await;
        snapshot
    }

    /// The window's `settings::sync` on a new snapshot.
    async fn sync(&mut self, app: &App) {
        for action in settings::sync(&mut self.screen, app) {
            if matches!(action, UserAction::FetchProfile { .. }) {
                self.fetches += 1;
            }
            self.send(action).await;
        }
    }

    fn now(&self) -> AppSnapshot {
        self.handle.snapshot()
    }

    async fn send(&self, action: UserAction) {
        self.events
            .send(CoreEvent::User(action))
            .await
            .expect("the runtime is running");
    }

    /// A click on the settings screen, and what the shell does about it, until the screen
    /// asks nothing more.
    async fn click(&mut self, message: Screen) {
        let mut pending = VecDeque::from([message]);
        while let Some(message) = pending.pop_front() {
            let app = self.now();
            settings::apply_local(&mut self.screen, &message);
            match settings::update_with(&mut self.screen, message, &app) {
                Outcome::None => {}
                Outcome::Action(action) => self.send(action).await,
                Outcome::Actions(actions) => {
                    for action in actions {
                        self.send(action).await;
                    }
                }
                Outcome::PickProfileImage(slot) => {
                    let picked = self.dialogs.pick_files(false).await.into_iter().next();
                    let file = match picked {
                        Some(picked) => self
                            .desktop
                            .describe(vec![picked.path])
                            .await
                            .into_iter()
                            .next(),
                        None => None,
                    };
                    pending.push_back(Screen::Profile(profile::Message::Picked(slot, file)));
                }
                Outcome::ReadProfileImage(request) => {
                    let bytes = self
                        .reader
                        .read(request.path.clone(), request.max)
                        .await
                        .ok()
                        .map(|bytes| Arc::new(bytes.as_slice().to_vec()));
                    pending.push_back(Screen::Profile(profile::Message::Read {
                        slot: request.slot,
                        file: request.file,
                        bytes,
                    }));
                }
                Outcome::KeepCroppedAvatar(png) => {
                    let file = self.desktop.keep_pasted(png.as_ref().clone());
                    self.cropped = Some(png);
                    pending.push_back(Screen::Profile(profile::Message::Cropped(file)));
                }
                other => panic!("the profile page asked for {other:?}"),
            }
        }
    }

    async fn page(&mut self, message: profile::Message) {
        self.click(Screen::Profile(message)).await;
    }

    /// Puts a file called `name` with `bytes` in the open dialog's queue.
    fn offer(&self, name: &str, bytes: &[u8]) -> PathBuf {
        let folder = self.dir.path().join("picked");
        std::fs::create_dir_all(&folder).expect("a folder for the picked files");
        let path = folder.join(name);
        std::fs::write(&path, bytes).expect("write the picked file");
        self.dialogs.queue.lock().unwrap().push_back(path.clone());
        path
    }

    /// The edits are in the form: the bar shows.
    async fn dirty(&mut self) -> AppSnapshot {
        self.wait_for("the bar", |app| selectors::bar(app).is_some())
            .await
    }

    /// The bar's "Save changes" once the edits are in, and the form clean again.
    async fn save_and_settle(&mut self) -> AppSnapshot {
        self.dirty().await;
        self.click(Screen::ProfileSave).await;
        self.wait_for("the save settled", |app| {
            app.profile_edit.write.is_none() && selectors::bar(app).is_none()
        })
        .await
    }

    /// "Save changes", answered with a refusal: in the bar, or under the field it names
    /// (#1560).
    async fn save_refused(&mut self) -> AppSnapshot {
        self.dirty().await;
        self.click(Screen::ProfileSave).await;
        self.wait_for("the refusal", |app| {
            selectors::bar(app).is_some_and(|bar| !bar.saving) && refusal(app).is_some()
        })
        .await
    }

    fn client(&self, app: &App) -> ApiClient {
        let token = app.session.token().expect("a token").clone();
        ApiClient::new(app.session.instance.clone(), Uuid::nil()).with_token(token)
    }

    /// What the devserver stored: its `GET /users/@me`.
    async fn stored(&self, app: &App) -> UserPrivate {
        self.client(app).me().await.expect("GET /users/@me")
    }

    /// `GET /media/{path}` of the devserver.
    async fn media(&self, app: &App, path: &str) -> Vec<u8> {
        self.client(app)
            .fetch_media(&format!("{}media/{path}", app.session.instance))
            .await
            .expect("the picture is served")
            .to_vec()
    }

    fn script(&self) -> ProfileScript {
        self.handle.profile_script().expect("the devserver runs")
    }

    /// Every REST exchange recorded so far, in order.
    fn rest(&self) -> Vec<Value> {
        rest_in(self.dir.path())
    }

    fn patches(&self) -> Vec<Value> {
        self.rest()
            .into_iter()
            .filter(|line| line["method"] == "PATCH" && line["path"] == "/api/v1/users/@me")
            .collect()
    }

    /// The recorded `PATCH /users/@me` exchanges once there are `count` of them.
    async fn patches_when(&self, count: usize) -> Vec<Value> {
        for _ in 0..300 {
            let patches = self.patches();
            if patches.len() >= count {
                return patches;
            }
            tokio::time::sleep(Duration::from_millis(100)).await;
        }
        panic!("{count} profile requests were never recorded");
    }

    /// Waits until the logout's `POST /auth/logout` has been answered.
    async fn logout_sent(&self) {
        for _ in 0..300 {
            if self
                .rest()
                .iter()
                .any(|line| line["method"] == "POST" && line["path"] == "/api/v1/auth/logout")
            {
                return;
            }
            tokio::time::sleep(Duration::from_millis(100)).await;
        }
        panic!("the logout was never recorded");
    }

    fn profile_gets(&self) -> usize {
        let path = format!("/api/v1/users/{ME}/profile");
        self.rest()
            .iter()
            .filter(|line| line["method"] == "GET" && line["path"] == path.as_str())
            .count()
    }
}

/// The REST exchanges recorded under `dir`.
fn rest_in(dir: &Path) -> Vec<Value> {
    std::fs::read_to_string(dir.join("record").join(REST_FILE))
        .unwrap_or_default()
        .lines()
        .filter_map(|line| serde_json::from_str::<Value>(line).ok())
        .collect()
}

/// A picture of `seed` in `content_type`: its bytes.
fn picture(kind: Kind, seed: &str, content_type: &str) -> Vec<u8> {
    let image = frames(kind, seed, false).remove(0);
    encode(&image, content_type).1
}

fn me(app: &App) -> &UserPrivate {
    app.session.user().expect("logged in")
}

fn form(app: &App) -> &flaxative_core::admin::form::Form<ProfileDraft> {
    app.profile_edit.form.as_ref().expect("the profile form")
}

/// The hash in an avatar's address (the still picture's, without `a_`).
fn avatar_hash(avatar: &Avatar) -> Option<String> {
    match avatar {
        Avatar::Remote(image) => image
            .still
            .path_segments()
            .and_then(|mut segments| segments.next_back())
            .map(|file| file.trim_end_matches(".webp").to_owned()),
        Avatar::Default(_) => None,
    }
}

/// The member list row of `user` in the selected community.
fn member_row(app: &App, user: Snowflake) -> Option<flaxative_ui::screens::main::MemberModel> {
    flaxative_ui::screens::main::model(app)
        .members?
        .into_iter()
        .flat_map(|group| group.members)
        .find(|member| member.user_id == user)
}

/// The rows of the open channel written by `user`.
fn message_rows_of(
    app: &App,
    user: Snowflake,
) -> Vec<flaxative_ui::widgets::message_row::RowModel> {
    let authors = app
        .messages
        .by_channel
        .get(&GENERAL)
        .map(|messages| {
            messages
                .items
                .values()
                .filter(|record| record.message.author.id == user)
                .map(|record| record.message.id)
                .collect::<Vec<_>>()
        })
        .unwrap_or_default();
    messages::model(app, &messages::State::default())
        .rows
        .into_iter()
        .filter(|row| authors.contains(&row.id))
        .collect()
}

/// Whether `text` holds a run of `len` or more base64 characters (an image's body).
fn has_base64_run(text: &str, len: usize) -> bool {
    let mut run = 0;
    for c in text.chars() {
        if c.is_ascii_alphanumeric() || c == '+' || c == '/' {
            run += 1;
            if run >= len {
                return true;
            }
        } else {
            run = 0;
        }
    }
    false
}

/// The log of the whole binary holds none of the marks, no picked file's name or path, no
/// data: URI, no base64 run and no password.
fn assert_clean_log(picked: &Path) {
    let text = String::from_utf8_lossy(&logs().lock().unwrap()).into_owned();
    assert!(!text.is_empty(), "the log was captured");
    assert!(!text.contains("BIO-MARK"), "a bio is in the log");
    assert!(!text.contains(NAME), "a display-name draft is in the log");
    assert!(!text.contains(FILE_MARK), "a file name is in the log");
    assert!(
        !text.contains(picked.to_string_lossy().as_ref()),
        "a picked file's path is in the log"
    );
    assert!(!text.contains("data:image"), "a data: URI is in the log");
    assert!(!has_base64_run(&text, 120), "a base64 run is in the log");
    assert!(!text.contains(WRONG_PASSWORD), "a password is in the log");
}

/// The recording holds no picked file's name or path, no image body and no password.
fn assert_clean_recording(dir: &Path) {
    let rest = std::fs::read_to_string(dir.join("record").join(REST_FILE)).unwrap_or_default();
    let gateway = std::fs::read_to_string(dir.join("record").join(flaxative::record::GATEWAY_FILE))
        .unwrap_or_default();
    assert!(!rest.is_empty(), "the session was recorded");
    let picked = dir.join("picked");
    for text in [&rest, &gateway] {
        assert!(!text.contains(FILE_MARK), "a file name is recorded");
        assert!(
            !text.contains(picked.to_string_lossy().as_ref()),
            "a picked file's path is recorded"
        );
        assert!(!has_base64_run(text, 120), "an image's bytes are recorded");
        assert!(
            !text.contains(&format!("\"password\":\"{DEMO_PASSWORD}\"")),
            "the password is recorded"
        );
        assert!(!text.contains(WRONG_PASSWORD), "a password is recorded");
    }
}

#[tokio::test(flavor = "multi_thread")]
#[allow(clippy::too_many_lines)]
async fn profile_editing_end_to_end() {
    let mut rig = Rig::start("profile").await;

    // The community and #general: the member list and the message rows.
    rig.send(UserAction::SelectGuild(Some(FORKED))).await;
    rig.send(UserAction::SelectChannel(GENERAL)).await;
    rig.wait_for("#general", |app| app.ui.selected_channel == Some(GENERAL))
        .await;
    rig.wait_for("the member list", |app| member_row(app, ME).is_some())
        .await;
    let ready = rig
        .wait_for("ada's messages", |app| {
            let rows = message_rows_of(app, ADA);
            !rows.is_empty()
        })
        .await;
    let scenario_user = me(&ready).clone();

    // "Edit profile" on the own popout opens Settings → Profile.
    rig.send(UserAction::OpenProfile {
        user_id: ME,
        guild_id: None,
        anchor: ProfileAnchor::default(),
    })
    .await;
    let app = rig
        .wait_for("the own popout", |app| popout::popout(app).is_some())
        .await;
    assert_eq!(
        popout::popout(&app).and_then(|card| card.action),
        Some(PopoutAction::EditProfile)
    );
    rig.send(UserAction::CloseProfile).await;
    rig.send(UserAction::OpenSettings(Some(SettingsTab::MyProfile)))
        .await;
    let app = rig
        .wait_for("the profile form", |app| {
            app.ui.settings == Some(SettingsTab::MyProfile) && app.profile_edit.form.is_some()
        })
        .await;
    assert_eq!(
        form(&app).draft,
        ProfileDraft::from_user(&scenario_user),
        "the scenario's values"
    );
    let page = selectors::page(&app);
    assert_eq!(page.username.name, scenario_user.username);
    assert!(page.username.can_change);
    assert!(page.limits.banner && page.limits.animated_avatar);
    assert!(selectors::bar(&app).is_none());
    let own = ProfileKey {
        user_id: ME,
        guild_id: None,
    };
    rig.wait_for("the own profile", |app| {
        app.profiles.entry(own).is_some() && !app.profiles.is_fetching(own)
    })
    .await;
    assert_eq!(rig.fetches, 1, "the tab asked for the own profile once");
    assert_eq!(
        rig.profile_gets(),
        1,
        "one GET: the tab is answered by the popout's fetch"
    );
    assert!(rig.patches().is_empty(), "nothing sent yet");

    // Typing: the bar shows, nothing is sent.
    rig.page(profile::Message::GlobalName(NAME.to_owned()))
        .await;
    rig.page(profile::Message::Pronouns("they/them".to_owned()))
        .await;
    rig.page(profile::Message::Bio(BIO.to_owned())).await;
    let app = rig
        .wait_for("the three texts", |app| {
            app.profile_edit
                .form
                .as_ref()
                .is_some_and(|form| form.draft.bio == BIO)
        })
        .await;
    let flash = selectors::bar(&app).expect("the bar").flash;
    assert!(rig.patches().is_empty(), "typing sends nothing");

    // Another tab, the close button and Escape: refused, the bar flashes.
    rig.click(Screen::SelectTab(SettingsTab::Appearance)).await;
    rig.click(Screen::Close).await;
    assert!(
        !profile::takes_escape(&rig.screen.profile, &rig.now()),
        "Escape is the screen's: it closes"
    );
    rig.click(Screen::Close).await;
    let app = rig
        .wait_for("three flashes", |app| {
            selectors::bar(app).is_some_and(|bar| bar.flash == flash + 3)
        })
        .await;
    assert_eq!(app.ui.settings, Some(SettingsTab::MyProfile), "still here");
    assert_eq!(form(&app).draft.bio, BIO, "the draft untouched");

    // Reset: clean, and the tab switch works.
    rig.click(Screen::ProfileReset).await;
    rig.wait_for("clean", |app| selectors::bar(app).is_none())
        .await;
    rig.click(Screen::SelectTab(SettingsTab::Appearance)).await;
    rig.wait_for("Appearance", |app| {
        app.ui.settings == Some(SettingsTab::Appearance) && app.profile_edit.form.is_none()
    })
    .await;
    rig.click(Screen::SelectTab(SettingsTab::MyProfile)).await;
    rig.wait_for("back on Profile", |app| {
        app.ui.settings == Some(SettingsTab::MyProfile) && app.profile_edit.form.is_some()
    })
    .await;

    // Edit again: the texts, a PNG avatar cropped, an accent colour.
    let png = picture(Kind::Avatar, "acceptance-png", "image/png");
    rig.offer(&format!("{FILE_MARK}-avatar.png"), &png);
    rig.page(profile::Message::GlobalName(NAME.to_owned()))
        .await;
    rig.page(profile::Message::Pronouns("they/them".to_owned()))
        .await;
    rig.page(profile::Message::Bio(BIO.to_owned())).await;
    rig.page(profile::Message::Change(ImageSlot::Avatar)).await;
    rig.page(profile::Message::UploadFile).await;
    assert!(
        rig.screen.profile.crop.is_some(),
        "a still avatar is cropped"
    );
    rig.page(profile::Message::Crop(CropStep::CropZoom(1.5)))
        .await;
    rig.page(profile::Message::Crop(CropStep::CropSave)).await;
    assert!(rig.screen.profile.crop.is_none());
    let cropped = rig.cropped.clone().expect("the cropped PNG");
    assert!(
        cropped.as_slice() != png.as_slice(),
        "the crop made a new PNG"
    );
    rig.page(profile::Message::AccentColor(0x003B_A55C)).await;
    let app = rig
        .wait_for("every edit in the draft", |app| {
            app.profile_edit.form.as_ref().is_some_and(|form| {
                form.draft.bio == BIO
                    && form.draft.accent_color == Some(0x003B_A55C)
                    && matches!(form.draft.avatar, ImageValue::Picked(_))
            })
        })
        .await;
    // The preview shows all of it.
    let preview = selectors::preview(&app);
    assert_eq!(preview.display_name, NAME);
    assert_eq!(preview.pronouns.as_deref(), Some("they/them"));
    assert_eq!(preview.bio.as_deref(), Some(BIO));
    assert_eq!(preview.accent, 0x003B_A55C);
    assert!(
        profile::pictures(&rig.screen.profile, &app)
            .avatar
            .is_some(),
        "the cropped picture in the preview"
    );
    assert!(
        rig.patches().is_empty(),
        "picking and cropping send nothing"
    );

    // Save: one request with exactly the changed members.
    let app = rig.save_and_settle().await;
    let patches = rig.patches_when(1).await;
    assert_eq!(patches.len(), 1, "one request");
    let body = patches[0]["request"].as_object().expect("a body");
    let mut members = body.keys().cloned().collect::<Vec<_>>();
    members.sort();
    assert_eq!(
        members,
        ["accent_color", "avatar", "bio", "global_name", "pronouns"],
        "only the changed members"
    );
    assert_eq!(body["avatar"], "data:image/png;base64,<redacted>");
    assert_eq!(app.admin.toast.as_deref(), Some(PROFILE_UPDATED));
    let hash = me(&app).avatar.clone().expect("an avatar");
    assert!(!hash.starts_with("a_"));
    assert_eq!(me(&app).global_name.as_deref(), Some(NAME));
    assert_eq!(me(&app).bio.as_deref(), Some(BIO));
    assert_eq!(me(&app).accent_color, Some(0x003B_A55C));
    let served = rig.media(&app, &format!("avatars/{ME}/{hash}.webp")).await;
    assert!(served == *cropped, "the cropped PNG, byte for byte");
    assert_eq!(
        avatar_hash(&flaxative_ui::screens::main::model(&app).user.avatar).as_deref(),
        Some(hash.as_str()),
        "the user area's avatar"
    );
    // The devserver's GUILD_MEMBER_UPDATE: the member list row's name and avatar (#1103).
    let app = rig
        .wait_for("the member list row", |app| {
            member_row(app, ME).is_some_and(|row| {
                row.name == NAME && avatar_hash(&row.avatar).as_deref() == Some(hash.as_str())
            })
        })
        .await;
    // The own popout opened again: the new bio, not the cached old one (the save made the
    // store forget the own profile).
    rig.send(UserAction::OpenProfile {
        user_id: ME,
        guild_id: None,
        anchor: ProfileAnchor::default(),
    })
    .await;
    let opened = rig
        .wait_for("the own popout with the new profile", |app| {
            popout::popout(app).is_some_and(|card| card.bio.is_some())
                && !app.profiles.is_fetching(own)
        })
        .await;
    let card = popout::popout(&opened).expect("the popout");
    assert_eq!(card.bio.as_deref(), Some(BIO));
    assert_eq!(card.display_name, NAME);
    assert_eq!(card.pronouns.as_deref(), Some("they/them"));
    rig.send(UserAction::CloseProfile).await;
    let stored = rig.stored(&app).await;
    assert_eq!(stored.bio.as_deref(), Some(BIO));
    assert_eq!(stored.pronouns.as_deref(), Some("they/them"));

    // A GIF avatar: its crop step (#1096), "Skip cropping", the bytes untouched, an animated
    // hash.
    let gif = picture(Kind::Avatar, "acceptance-gif", "image/gif");
    rig.offer(&format!("{FILE_MARK}-avatar.gif"), &gif);
    rig.page(profile::Message::Change(ImageSlot::Avatar)).await;
    rig.page(profile::Message::UploadFile).await;
    assert!(
        rig.screen
            .profile
            .crop
            .as_ref()
            .is_some_and(profile::AvatarCrop::is_animated),
        "a GIF's crop step"
    );
    rig.page(profile::Message::Crop(CropStep::CropSkip)).await;
    let app = rig.save_and_settle().await;
    let hash = me(&app).avatar.clone().expect("an avatar");
    assert!(hash.starts_with("a_"), "animated: {hash}");
    let served = rig.media(&app, &format!("avatars/{ME}/{hash}.webp")).await;
    assert!(served == gif, "the GIF untouched");
    let patches = rig.patches_when(2).await;
    assert_eq!(
        patches[1]["request"]["avatar"],
        "data:image/gif;base64,<redacted>"
    );
    assert_eq!(
        patches[1]["request"].as_object().map(serde_json::Map::len),
        Some(1),
        "only the avatar"
    );

    // "Remove avatar": `null`.
    rig.page(profile::Message::Remove(ImageSlot::Avatar)).await;
    let app = rig.save_and_settle().await;
    assert!(me(&app).avatar.is_none());
    let patches = rig.patches_when(3).await;
    assert_eq!(patches[2]["request"]["avatar"], Value::Null);
    assert_eq!(
        patches[2]["request"].as_object().map(serde_json::Map::len),
        Some(1)
    );
    assert!(rig.stored(&app).await.avatar.is_none());

    // A banner: a 16:9 picture cropped to 17:6 (#1096), sent as the crop's PNG.
    let banner = picture(Kind::Banner, "acceptance-banner", "image/jpeg");
    rig.offer(&format!("{FILE_MARK}-banner.jpg"), &banner);
    rig.page(profile::Message::Change(ImageSlot::Banner)).await;
    rig.page(profile::Message::UploadFile).await;
    assert!(
        rig.screen
            .profile
            .crop
            .as_ref()
            .is_some_and(|open| open.slot == ImageSlot::Banner),
        "the banner's crop step"
    );
    rig.page(profile::Message::Crop(CropStep::CropSave)).await;
    let cropped = rig.cropped.clone().expect("the cropped banner");
    let decoded = ::image::load_from_memory(&cropped).expect("a PNG");
    assert_eq!((decoded.width(), decoded.height()), (192, 68), "17:6");
    let app = rig.save_and_settle().await;
    let banner_hash = me(&app).banner.clone().expect("a banner");
    let served = rig
        .media(&app, &format!("banners/{ME}/{banner_hash}.webp"))
        .await;
    assert!(served == *cropped, "the cropped banner");
    let patches = rig.patches_when(4).await;
    assert_eq!(
        patches[3]["request"]["banner"],
        "data:image/png;base64,<redacted>"
    );

    // The account's other session saves the profile while the form is clean: it follows.
    rig.script().trigger("other-device").expect("the step");
    let app = rig
        .wait_for("the form follows the other device", |app| {
            app.profile_edit
                .form
                .as_ref()
                .is_some_and(|form| form.draft.global_name == "Charlie (laptop)")
        })
        .await;
    let draft = &form(&app).draft;
    assert_eq!(draft.bio, "Saved on another device.");
    assert_eq!(draft.pronouns, "");
    assert_eq!(draft.accent_color, Some(3_066_993));
    assert!(selectors::bar(&app).is_none(), "still clean");

    // Again while dirty: the touched field keeps the user's text, the others follow.
    rig.page(profile::Message::GlobalName(NAME.to_owned()))
        .await;
    rig.save_and_settle().await;
    rig.page(profile::Message::Bio(format!("{BIO} (mine)")))
        .await;
    rig.dirty().await;
    rig.script().trigger("other-device").expect("the step");
    let app = rig
        .wait_for("the untouched field follows", |app| {
            app.profile_edit
                .form
                .as_ref()
                .is_some_and(|form| form.draft.global_name == "Charlie (laptop)")
        })
        .await;
    assert_eq!(form(&app).draft.bio, format!("{BIO} (mine)"), "kept");
    assert!(selectors::bar(&app).is_some(), "still dirty");
    rig.click(Screen::ProfileReset).await;
    rig.wait_for("clean", |app| selectors::bar(app).is_none())
        .await;

    // Another member's new look reaches the store, and their name and avatar the member list
    // and the message rows, without any request (#1103). (Ada's nickname in Forked is "ada",
    // which wins over the display name in both.)
    let requests = rig.rest().len();
    rig.script().trigger("ada-new-look").expect("the step");
    let app = rig
        .wait_for("ada's new look", |app| {
            app.users.get(ADA).is_some_and(|ada| {
                ada.avatar.as_deref() == Some("5ad1c0de")
                    && ada.global_name.as_deref() == Some("Ada L.")
            })
        })
        .await;
    let name = flaxative_core::selectors::members::display_name(&app, ADA, Some(FORKED));
    let row = member_row(&app, ADA).expect("ada's row");
    assert_eq!(row.name, name);
    assert_eq!(avatar_hash(&row.avatar).as_deref(), Some("5ad1c0de"));
    let rows = message_rows_of(&app, ADA);
    assert!(!rows.is_empty());
    assert!(rows.iter().all(|row| row.author == name));
    assert!(
        rows.iter()
            .all(|row| avatar_hash(&row.avatar).as_deref() == Some("5ad1c0de")),
        "the new avatar on her old messages"
    );
    assert_eq!(
        flaxative_core::selectors::members::display_name(&app, ADA, None),
        "Ada L.",
        "her new name outside the community"
    );
    assert_eq!(rig.rest().len(), requests, "no request for it");

    // A file over the limit, then a text file named `.png`: each refused, the draft intact.
    rig.page(profile::Message::Bio(format!("{BIO} kept"))).await;
    rig.dirty().await;
    let big = rig.offer(&format!("{FILE_MARK}-big.png"), b"");
    std::fs::File::options()
        .write(true)
        .open(&big)
        .and_then(|file| file.set_len(10 * 1024 * 1024 + 1))
        .expect("a large file");
    rig.page(profile::Message::Change(ImageSlot::Avatar)).await;
    rig.page(profile::Message::UploadFile).await;
    let app = rig
        .wait_for("the alert", |app| app.profile_edit.notice.is_some())
        .await;
    let notice = app.profile_edit.notice.expect("a notice");
    assert!(matches!(
        notice,
        ImageNotice::TooLarge {
            slot: ImageSlot::Avatar,
            ..
        }
    ));
    assert!(
        notice
            .message()
            .starts_with("Avatar file is too large. Choose a file smaller than 10"),
        "the original's alert"
    );
    assert_eq!(form(&app).draft.bio, format!("{BIO} kept"));
    assert!(matches!(form(&app).draft.avatar, ImageValue::Server(None)));
    rig.page(profile::Message::DismissNotice).await;
    let before = rig.patches().len();
    rig.offer(&format!("{FILE_MARK}-text.png"), b"not a picture at all\n");
    rig.page(profile::Message::Change(ImageSlot::Avatar)).await;
    rig.page(profile::Message::UploadFile).await;
    let app = rig.save_refused().await;
    let error = refusal(&app).expect("an error");
    assert!(!error.contains(FILE_MARK), "no file name in the message");
    assert!(!error.is_empty());
    assert_eq!(
        form(&app).draft.bio,
        format!("{BIO} kept"),
        "the draft intact"
    );
    assert!(matches!(form(&app).draft.avatar, ImageValue::Picked(_)));
    assert_eq!(rig.patches_when(before + 1).await[before]["status"], 400);
    rig.click(Screen::ProfileReset).await;
    rig.wait_for("clean", |app| selectors::bar(app).is_none())
        .await;

    // `avatar_changes_allowed` (25 in thirty minutes) exhausted: the server's message (in the
    // bar, or under the avatar when it names the field, #1560), the draft intact.
    let mut refused = None;
    for round in 0..30 {
        let bytes = picture(
            Kind::Avatar,
            &format!("acceptance-round-{round}"),
            "image/png",
        );
        rig.offer(&format!("{FILE_MARK}-round.png"), &bytes);
        rig.page(profile::Message::Bio(format!("{BIO} round")))
            .await;
        rig.page(profile::Message::Change(ImageSlot::Avatar)).await;
        rig.page(profile::Message::UploadFile).await;
        rig.page(profile::Message::Crop(CropStep::CropSkip)).await;
        rig.dirty().await;
        rig.click(Screen::ProfileSave).await;
        let app = rig
            .wait_for("the save answered", |app| {
                app.profile_edit.write.is_none()
                    && (selectors::bar(app).is_none() || refusal(app).is_some())
            })
            .await;
        if let Some(error) = refusal(&app).filter(|_| selectors::bar(&app).is_some()) {
            refused = Some((round, error, app));
            break;
        }
    }
    let (round, error, app) = refused.expect("the avatar limit was reached");
    assert!(round > 0, "some avatar changes were accepted first");
    assert!(!error.is_empty(), "the server's message");
    assert_eq!(
        form(&app).draft.bio,
        format!("{BIO} round"),
        "the draft intact"
    );
    assert!(matches!(form(&app).draft.avatar, ImageValue::Picked(_)));
    rig.click(Screen::ProfileReset).await;
    rig.wait_for("clean", |app| selectors::bar(app).is_none())
        .await;

    // "Change username": refused while dirty.
    rig.page(profile::Message::Bio(format!("{BIO} dirty")))
        .await;
    let app = rig.dirty().await;
    let flash = selectors::bar(&app).expect("the bar").flash;
    rig.page(profile::Message::ChangeUsername).await;
    let app = rig
        .wait_for("the flash", |app| {
            selectors::bar(app).is_some_and(|bar| bar.flash == flash + 1)
        })
        .await;
    assert!(selectors::username(&app).is_none(), "no modal while dirty");
    rig.click(Screen::ProfileReset).await;
    rig.wait_for("clean", |app| selectors::bar(app).is_none())
        .await;

    // Clean: the modal; a taken name: the identity check comes first (as on the server),
    // then the server's message.
    rig.page(profile::Message::ChangeUsername).await;
    rig.wait_for("the modal", |app| selectors::username(app).is_some())
        .await;
    rig.click(Screen::Username(username_modal::Message::Input(
        "taken_name".to_owned(),
    )))
    .await;
    rig.wait_for("the name typed", |app| {
        selectors::username(app).is_some_and(|modal| modal.draft == "taken_name")
    })
    .await;
    rig.click(Screen::Username(username_modal::Message::Submit))
        .await;
    rig.wait_for("the identity check", |app| app.admin.sudo.prompt.is_some())
        .await;
    rig.send(UserAction::Admin(AdminAction::Sudo(SudoAction::Submit(
        SudoAnswer::Password(SecretString::from(DEMO_PASSWORD.to_owned())),
    ))))
    .await;
    let app = rig
        .wait_for("the taken name refused", |app| {
            selectors::username(app).is_some_and(|modal| modal.error.is_some() && !modal.saving)
        })
        .await;
    assert_eq!(
        selectors::username(&app)
            .and_then(|modal| modal.error)
            .as_deref(),
        Some("This username is already taken.")
    );
    assert!(app.admin.sudo.prompt.is_none());
    assert_eq!(me(&app).username, scenario_user.username, "unchanged");
    // A free name: the identity check again, a wrong password, then the right one.
    rig.click(Screen::Username(username_modal::Message::Input(
        "charlie_d".to_owned(),
    )))
    .await;
    rig.wait_for("the name typed", |app| {
        selectors::username(app).is_some_and(|modal| modal.draft == "charlie_d")
    })
    .await;
    rig.click(Screen::Username(username_modal::Message::Submit))
        .await;
    rig.wait_for("the identity check", |app| app.admin.sudo.prompt.is_some())
        .await;
    rig.send(UserAction::Admin(AdminAction::Sudo(SudoAction::Submit(
        SudoAnswer::Password(SecretString::from(WRONG_PASSWORD.to_owned())),
    ))))
    .await;
    rig.wait_for("the wrong password refused", |app| {
        app.admin
            .sudo
            .prompt
            .as_ref()
            .is_some_and(|prompt| prompt.error.is_some())
    })
    .await;
    assert_eq!(
        rig.now().session.user().map(|me| me.username.clone()),
        Some(scenario_user.username.clone())
    );
    rig.send(UserAction::Admin(AdminAction::Sudo(SudoAction::Submit(
        SudoAnswer::Password(SecretString::from(DEMO_PASSWORD.to_owned())),
    ))))
    .await;
    let app = rig
        .wait_for("Username updated", |app| {
            app.session
                .user()
                .is_some_and(|me| me.username == "charlie_d")
                && selectors::username(app).is_none()
        })
        .await;
    assert_eq!(app.admin.toast.as_deref(), Some(USERNAME_UPDATED));
    assert!(app.admin.sudo.prompt.is_none());
    assert_eq!(selectors::page(&app).username.name, "charlie_d");
    assert_eq!(
        rig.stored(&app).await.username,
        "charlie_d",
        "the devserver agrees"
    );
    let renames = rig
        .patches()
        .into_iter()
        .filter(|line| line["request"].get("username").is_some())
        .collect::<Vec<_>>();
    assert!(
        renames
            .iter()
            .all(|line| line["request"].as_object().map(serde_json::Map::len) <= Some(2)),
        "the username (and the answer) only"
    );
    assert_eq!(renames.last().expect("a rename")["status"], 200);

    // A mention-preference write and a profile save in flight together settle each their
    // own.
    rig.page(profile::Message::Pronouns("she/her".to_owned()))
        .await;
    rig.dirty().await;
    let before = rig.patches().len();
    rig.send(UserAction::Shell(ShellAction::NotificationPrefs(
        NotificationPrefsAction::SetMentionPreference(MentionPreference::PreferNoMention),
    )))
    .await;
    rig.click(Screen::ProfileSave).await;
    let app = rig
        .wait_for("both settled", |app| {
            app.machine.shell.notif_prefs.mention_writes.is_empty()
                && app.profile_edit.write.is_none()
                && selectors::bar(app).is_none()
        })
        .await;
    assert_eq!(me(&app).pronouns.as_deref(), Some("she/her"));
    let stored = rig.stored(&app).await;
    assert_eq!(stored.pronouns.as_deref(), Some("she/her"));
    assert_eq!(stored.mention_flags, me(&app).mention_flags);
    let both = rig.patches_when(before + 2).await.split_off(before);
    assert!(
        both.iter()
            .any(|line| line["request"].get("mention_flags").is_some()
                && line["request"].get("pronouns").is_none())
    );
    assert!(
        both.iter()
            .any(|line| line["request"].get("pronouns").is_some()
                && line["request"].get("mention_flags").is_none())
    );

    // Log out with a dirty draft: dropped. Log in again: a clean form with the server's
    // values.
    rig.page(profile::Message::Bio(format!("{BIO} never saved")))
        .await;
    rig.dirty().await;
    let before = rig.patches().len();
    rig.click(Screen::LogOut).await;
    let app = rig
        .wait_for("logged out", |app| {
            matches!(app.session.auth, Auth::LoggedOut { .. })
        })
        .await;
    assert!(app.profile_edit.form.is_none(), "the draft dropped");
    // The logout's request goes out after the store has logged out. The devserver hands a
    // login the session token its user already has, so a login that reached it first got
    // the token the logout then ended, and the new session expired at once: no profile form
    // (#1544). A user logs in again after the logout went out.
    rig.logout_sent().await;
    rig.send(UserAction::SubmitLogin {
        login: DEMO_LOGIN.to_owned(),
        password: SecretString::from(DEMO_PASSWORD.to_owned()),
    })
    .await;
    rig.logged_in().await;
    // The new session's READY has what was saved before (#1104).
    rig.wait_for("READY with the saved profile", |app| {
        app.session
            .user()
            .is_some_and(|user| user.pronouns.as_deref() == Some("she/her"))
    })
    .await;
    rig.send(UserAction::OpenSettings(Some(SettingsTab::MyProfile)))
        .await;
    let app = rig
        .wait_for("the profile form again", |app| {
            app.ui.settings == Some(SettingsTab::MyProfile) && app.profile_edit.form.is_some()
        })
        .await;
    assert!(selectors::bar(&app).is_none(), "clean");
    // The values of the new session's READY, which has what was saved before (#1104).
    assert_eq!(
        form(&app).draft,
        ProfileDraft::from_user(me(&app)),
        "the server's values"
    );
    assert_eq!(form(&app).draft.pronouns, "she/her", "the saved profile");
    assert_eq!(form(&app).server, form(&app).draft);
    assert_ne!(form(&app).draft.bio, format!("{BIO} never saved"));
    assert_eq!(
        rig.patches().len(),
        before,
        "the dropped draft was never sent"
    );

    let picked = rig.dir.path().join("picked");
    let Rig { handle, dir, .. } = rig;
    handle.shutdown().await;
    assert_clean_log(&picked);
    assert_clean_recording(dir.path());
}

#[tokio::test(flavor = "multi_thread")]
async fn without_the_grants() {
    let mut rig = Rig::start("profile_restricted").await;
    rig.send(UserAction::OpenSettings(Some(SettingsTab::MyProfile)))
        .await;
    let app = rig
        .wait_for("the profile form", |app| app.profile_edit.form.is_some())
        .await;

    // The banner row is the sentence: "Change banner" opens no dialog.
    let page = selectors::page(&app);
    assert!(!page.limits.banner, "no banner grant");
    assert!(!page.limits.animated_avatar, "no animated avatars");
    assert_eq!(
        BANNERS_NOT_ENABLED,
        "Profile banners are not enabled on this instance."
    );
    let asked = *rig.dialogs.asked.lock().unwrap();
    rig.page(profile::Message::Change(ImageSlot::Banner)).await;
    rig.page(profile::Message::UploadFile).await;
    assert_eq!(*rig.dialogs.asked.lock().unwrap(), asked, "no dialog");

    // A GIF avatar is refused before any request.
    let gif = picture(Kind::Avatar, "restricted-gif", "image/gif");
    assert!(gif.len() < 65_536, "under the restricted limit");
    rig.offer(&format!("{FILE_MARK}-restricted.gif"), &gif);
    rig.page(profile::Message::Change(ImageSlot::Avatar)).await;
    rig.page(profile::Message::UploadFile).await;
    assert!(rig.screen.profile.crop.is_none(), "a GIF is not cropped");
    let app = rig
        .wait_for("the refusal", |app| app.profile_edit.notice.is_some())
        .await;
    let notice = app.profile_edit.notice.expect("a notice");
    assert_eq!(notice, ImageNotice::AnimatedAvatarNotAllowed);
    assert_eq!(notice.title(), ANIMATED_AVATARS_NOT_AVAILABLE);
    assert_eq!(notice.message(), ANIMATED_AVATARS_NOT_AVAILABLE_MESSAGE);
    assert!(selectors::bar(&app).is_none(), "the draft unchanged");
    assert!(rig.patches().is_empty(), "nothing sent");

    let picked = rig.dir.path().join("picked");
    let Rig { handle, dir, .. } = rig;
    handle.shutdown().await;
    assert!(
        rest_in(dir.path())
            .iter()
            .all(|line| line["method"] != "PATCH")
    );
    assert_clean_log(&picked);
    assert_clean_recording(dir.path());
}

/// The last save's refusal: the bar's error, else the messages under the fields (#1560).
fn refusal(app: &App) -> Option<String> {
    if let Some(error) = selectors::bar(app).and_then(|bar| bar.error) {
        return Some(error);
    }
    let errors = &app.profile_edit.errors;
    let fields: Vec<&str> = [
        &errors.global_name,
        &errors.pronouns,
        &errors.bio,
        &errors.accent_color,
        &errors.avatar,
        &errors.banner,
        &errors.timezone,
    ]
    .into_iter()
    .filter_map(|error| error.as_deref())
    .collect();
    (!fields.is_empty()).then(|| fields.join(" "))
}
