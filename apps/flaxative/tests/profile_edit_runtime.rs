//! The profile runtime (Profile plan, Task 8; spec §7, §10) against an in-process `DevServer`
//! playing `fixtures/scenarios/profile.toml`.
//!
//! Every test goes through the whole runtime: the form or the username modal is driven with
//! store actions, the runtime carries `UpdateProfile` out (the picked files read, the body
//! built, the identity check's answer merged), and the answer and the `USER_UPDATE` come
//! back into the store. The devserver's own `GET /users/@me` and picture routes say what it
//! stored; the `--record` sink says what was sent. The log of the whole process is captured
//! (one global subscriber for this binary) and must hold no content. Nothing here needs a
//! display or leaves the loopback interface.

#![cfg(feature = "devserver")]

use std::io::{self, Write};
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex, OnceLock};
use std::time::Duration;

use flaxative::record::REST_FILE;
use flaxative::{AppSnapshot, Config, Handle, Runtime, VoiceBackend};
use flaxative_audio::NullHost;
use flaxative_core::admin::{SudoAction, SudoAnswer};
use flaxative_core::chat::{FileRef, FileSource};
use flaxative_core::event::SettingsTab;
use flaxative_core::profile_edit::{ProfileAction, ProfileField, UsernameAction};
use flaxative_core::selectors::profile_edit as selectors;
use flaxative_core::shell::ShellAction;
use flaxative_core::shell::notif_prefs::{MentionPreference, NotificationPrefsAction};
use flaxative_core::{AdminAction, App, Auth, CoreEvent, UserAction};
use flaxative_platform::Paths;
use flaxative_voice::FakeRoom;
use fluxer_api::ApiClient;
use fluxer_devserver::DEMO_PASSWORD;
use fluxer_devserver::images::{Kind, encode, frames};
use fluxer_proto::{Snowflake, UserPrivate};
use secrecy::SecretString;
use serde_json::Value;
use tokio::sync::mpsc;
use uuid::Uuid;

/// The signed-in user (charlie).
const ME: Snowflake = Snowflake(1_554_240_000_000_000_001);
const STEP: Duration = Duration::from_secs(30);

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

/// The whole runtime on the `profile` scenario, recording into its temporary directory.
struct Rig {
    events: mpsc::Sender<CoreEvent>,
    handle: Handle,
    dir: tempfile::TempDir,
}

impl Rig {
    async fn start() -> Rig {
        logs();
        let dir = tempfile::tempdir().expect("temp dir");
        let (room, _room_control) = FakeRoom::new();
        let (host, audio) = NullHost::new();
        let config = Config {
            devserver: Some("profile".to_owned()),
            record: Some(dir.path().join("record")),
            ..Config::default()
        };
        let (events, _applied, handle) =
            Runtime::new(config, Paths::under(&dir.path().join("home")))
                .with_voice_backend(VoiceBackend::paced_null(room, host, audio))
                .start();
        let rig = Rig {
            events,
            handle,
            dir,
        };
        rig.wait_for("login and READY", |app| {
            matches!(app.session.auth, Auth::LoggedIn { .. }) && app.session.user().is_some()
        })
        .await;
        rig
    }

    async fn wait_for(&self, what: &str, condition: impl Fn(&App) -> bool) -> AppSnapshot {
        let mut snapshots = self.handle.snapshots();
        let snapshot = tokio::time::timeout(STEP, snapshots.wait_for(|app| condition(app)))
            .await
            .unwrap_or_else(|_| panic!("timed out waiting for: {what}"))
            .unwrap_or_else(|_| panic!("the runtime stopped while waiting for: {what}"));
        AppSnapshot::clone(&snapshot)
    }

    async fn send(&self, action: UserAction) {
        self.events
            .send(CoreEvent::User(action))
            .await
            .expect("the runtime is running");
    }

    async fn profile(&self, action: ProfileAction) {
        self.send(UserAction::Profile(action)).await;
    }

    async fn edit(&self, field: ProfileField) {
        self.profile(ProfileAction::Edit(field)).await;
    }

    /// Settings → Profile, with the form built.
    async fn open_tab(&self) {
        self.send(UserAction::OpenSettings(Some(SettingsTab::MyProfile)))
            .await;
        self.wait_for("the profile form", |app| app.profile_edit.form.is_some())
            .await;
    }

    /// The edits sent so far are in the form: the bar shows.
    async fn dirty(&self) {
        self.wait_for("the edits in the form", |app| selectors::bar(app).is_some())
            .await;
    }

    /// "Save changes" once the edits are in, and the form clean again (the answer taken).
    async fn save_and_settle(&self) -> AppSnapshot {
        self.dirty().await;
        self.profile(ProfileAction::Save).await;
        self.wait_for("the save settled", |app| {
            app.profile_edit.write.is_none() && selectors::bar(app).is_none()
        })
        .await
    }

    /// A client of the devserver signed in with the store's own token.
    fn client(&self, app: &App) -> ApiClient {
        let token = app.session.token().expect("a token").clone();
        ApiClient::new(app.session.instance.clone(), Uuid::nil()).with_token(token)
    }

    /// What the devserver stored: its `GET /users/@me`.
    async fn stored(&self, app: &App) -> UserPrivate {
        self.client(app).me().await.expect("GET /users/@me")
    }

    /// `GET /media/{path}` of the devserver: the bytes it serves.
    async fn media(&self, app: &App, path: &str) -> Vec<u8> {
        self.client(app)
            .fetch_media(&format!("{}media/{path}", app.session.instance))
            .await
            .expect("the picture is served")
            .to_vec()
    }

    /// The `PATCH /users/@me` exchanges of the recording, in order.
    fn recorded_patches(&self) -> Vec<Value> {
        patches_in(self.dir.path())
    }

    /// Writes `bytes` as a picked file called `name`.
    fn pick(&self, id: u64, name: &str, content_type: &str, bytes: &[u8]) -> FileRef {
        let picked = self.dir.path().join("picked");
        std::fs::create_dir_all(&picked).expect("a folder for the picked files");
        let path = picked.join(name);
        std::fs::write(&path, bytes).expect("write the picked file");
        file(id, path, name, content_type, bytes.len() as u64)
    }
}

fn file(id: u64, path: PathBuf, name: &str, content_type: &str, size: u64) -> FileRef {
    FileRef {
        id,
        source: FileSource::Path(path),
        name: name.to_owned(),
        size,
        content_type: content_type.to_owned(),
    }
}

/// The `PATCH /users/@me` exchanges recorded under `dir`, in order.
fn patches_in(dir: &Path) -> Vec<Value> {
    std::fs::read_to_string(dir.join("record").join(REST_FILE))
        .unwrap_or_default()
        .lines()
        .map(|line| serde_json::from_str::<Value>(line).expect("a JSON line"))
        .filter(|line| line["method"] == "PATCH" && line["path"] == "/api/v1/users/@me")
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

#[tokio::test(flavor = "multi_thread")]
async fn text_save_round_trip() {
    let rig = Rig::start().await;
    rig.open_tab().await;
    rig.edit(ProfileField::GlobalName("Charlie D.".to_owned()))
        .await;
    rig.edit(ProfileField::Bio("Writes a native client.".to_owned()))
        .await;
    let app = rig.save_and_settle().await;
    assert_eq!(me(&app).global_name.as_deref(), Some("Charlie D."));
    assert_eq!(me(&app).bio.as_deref(), Some("Writes a native client."));
    let stored = rig.stored(&app).await;
    assert_eq!(
        stored.global_name,
        me(&app).global_name,
        "the server agrees"
    );
    assert_eq!(stored.bio, me(&app).bio);
    assert_eq!(stored.pronouns, me(&app).pronouns);
    let patches = rig.recorded_patches();
    assert_eq!(patches.len(), 1, "one request");
    let body = patches[0]["request"].as_object().expect("a body");
    let mut members = body.keys().cloned().collect::<Vec<_>>();
    members.sort();
    assert_eq!(members, ["bio", "global_name"], "only the changed members");
    rig.handle.shutdown().await;
}

#[tokio::test(flavor = "multi_thread")]
async fn avatar_png_bytes_arrive_unchanged() {
    let rig = Rig::start().await;
    let ready = rig.wait_for("ready", |_| true).await;
    let before = me(&ready).avatar.clone();
    let bytes = picture(Kind::Avatar, "png-avatar", "image/png");
    let avatar = rig.pick(1, "avatar.png", "image/png", &bytes);
    rig.open_tab().await;
    rig.edit(ProfileField::Avatar(Some(avatar))).await;
    let app = rig.save_and_settle().await;
    let hash = me(&app).avatar.clone().expect("an avatar");
    assert_ne!(Some(&hash), before.as_ref(), "a new avatar");
    assert!(!hash.starts_with("a_"), "{hash}");
    assert_eq!(
        rig.stored(&app).await.avatar.as_deref(),
        Some(hash.as_str())
    );
    let served = rig.media(&app, &format!("avatars/{ME}/{hash}.webp")).await;
    assert!(served == bytes, "byte for byte");
    let patches = rig.recorded_patches();
    assert_eq!(patches.len(), 1);
    assert_eq!(
        patches[0]["request"]["avatar"], "data:image/png;base64,<redacted>",
        "sent as a data: URI"
    );
    rig.handle.shutdown().await;
}

#[tokio::test(flavor = "multi_thread")]
async fn avatar_gif_bytes_arrive_unchanged() {
    let rig = Rig::start().await;
    let bytes = picture(Kind::Avatar, "gif-avatar", "image/gif");
    let avatar = rig.pick(1, "avatar.gif", "image/gif", &bytes);
    rig.open_tab().await;
    rig.edit(ProfileField::Avatar(Some(avatar))).await;
    let app = rig.save_and_settle().await;
    let hash = me(&app).avatar.clone().expect("an avatar");
    assert!(hash.starts_with("a_"), "animated: {hash}");
    let served = rig.media(&app, &format!("avatars/{ME}/{hash}.webp")).await;
    assert!(served == bytes, "the GIF untouched");
    assert_eq!(
        rig.recorded_patches()[0]["request"]["avatar"],
        "data:image/gif;base64,<redacted>"
    );
    rig.handle.shutdown().await;
}

#[tokio::test(flavor = "multi_thread")]
async fn avatar_and_banner_in_one_request() {
    let rig = Rig::start().await;
    let avatar_bytes = picture(Kind::Avatar, "both-avatar", "image/png");
    let banner_bytes = picture(Kind::Banner, "both-banner", "image/jpeg");
    let avatar = rig.pick(1, "avatar.png", "image/png", &avatar_bytes);
    let banner = rig.pick(2, "banner.jpg", "image/jpeg", &banner_bytes);
    rig.open_tab().await;
    rig.edit(ProfileField::Avatar(Some(avatar))).await;
    rig.edit(ProfileField::Banner(Some(banner))).await;
    let app = rig.save_and_settle().await;
    let avatar_hash = me(&app).avatar.clone().expect("an avatar");
    let banner_hash = me(&app).banner.clone().expect("a banner");
    let served = rig
        .media(&app, &format!("avatars/{ME}/{avatar_hash}.webp"))
        .await;
    assert!(served == avatar_bytes, "the avatar as picked");
    let served = rig
        .media(&app, &format!("banners/{ME}/{banner_hash}.webp"))
        .await;
    assert!(served == banner_bytes, "the banner as picked");
    let patches = rig.recorded_patches();
    assert_eq!(patches.len(), 1, "one request for both");
    assert_eq!(
        patches[0]["request"]["avatar"],
        "data:image/png;base64,<redacted>"
    );
    assert_eq!(
        patches[0]["request"]["banner"],
        "data:image/jpeg;base64,<redacted>"
    );
    rig.handle.shutdown().await;
}

#[tokio::test(flavor = "multi_thread")]
async fn unreadable_file_fails_without_a_request() {
    let rig = Rig::start().await;
    let missing = file(
        1,
        rig.dir.path().join("picked").join("gone.png"),
        "gone.png",
        "image/png",
        2048,
    );
    rig.open_tab().await;
    rig.edit(ProfileField::Bio("Kept after the failure.".to_owned()))
        .await;
    rig.edit(ProfileField::Avatar(Some(missing))).await;
    rig.dirty().await;
    rig.profile(ProfileAction::Save).await;
    let app = rig
        .wait_for("the save failed", |app| {
            selectors::bar(app).is_some_and(|bar| !bar.saving && bar.error.is_some())
        })
        .await;
    let error = selectors::bar(&app)
        .and_then(|bar| bar.error)
        .expect("an error");
    assert!(!error.contains("gone.png"), "no file name in the message");
    assert_eq!(
        app.profile_edit.form.as_ref().expect("form").draft.bio,
        "Kept after the failure.",
        "the draft stays"
    );
    assert!(rig.recorded_patches().is_empty(), "nothing was sent");
    assert_ne!(
        rig.stored(&app).await.bio.as_deref(),
        Some("Kept after the failure.")
    );
    rig.handle.shutdown().await;
}

#[tokio::test(flavor = "multi_thread")]
async fn username_change_with_the_identity_check() {
    let rig = Rig::start().await;
    rig.open_tab().await;
    rig.profile(ProfileAction::Username(UsernameAction::Open))
        .await;
    rig.wait_for("the username modal", |app| {
        selectors::username(app).is_some()
    })
    .await;
    rig.profile(ProfileAction::Username(UsernameAction::Edit(
        "charlie_d".to_owned(),
    )))
    .await;
    rig.profile(ProfileAction::Username(UsernameAction::Submit))
        .await;
    rig.wait_for("the identity check", |app| app.admin.sudo.prompt.is_some())
        .await;
    rig.send(UserAction::Admin(AdminAction::Sudo(SudoAction::Submit(
        SudoAnswer::Password(SecretString::from(DEMO_PASSWORD.to_owned())),
    ))))
    .await;
    let app = rig
        .wait_for("the new username", |app| {
            app.session
                .user()
                .is_some_and(|me| me.username == "charlie_d")
        })
        .await;
    let app = if selectors::username(&app).is_some() {
        rig.wait_for("the modal closed", |app| selectors::username(app).is_none())
            .await
    } else {
        app
    };
    assert!(app.admin.sudo.prompt.is_none());
    assert_eq!(rig.stored(&app).await.username, "charlie_d");
    let patches = rig.recorded_patches();
    assert_eq!(patches.len(), 2, "refused, then sent with the answer");
    assert_eq!(patches[0]["status"], 403);
    assert_eq!(patches[1]["status"], 200);
    assert_eq!(patches[1]["request"]["username"], "charlie_d");
    assert_eq!(patches[1]["request"]["password"], "<redacted>");
    rig.handle.shutdown().await;
}

#[tokio::test(flavor = "multi_thread")]
async fn refusal_message_reaches_the_form() {
    let rig = Rig::start().await;
    rig.open_tab().await;
    rig.edit(ProfileField::GlobalName("everyone".to_owned()))
        .await;
    rig.dirty().await;
    rig.profile(ProfileAction::Save).await;
    let app = rig
        .wait_for("the refusal", |app| {
            selectors::bar(app).is_some_and(|bar| !bar.saving)
                && app.profile_edit.errors.global_name.is_some()
        })
        .await;
    // Under the field it names, not in the bar (#1560).
    assert_eq!(
        app.profile_edit.errors.global_name.as_deref(),
        Some("Global name can't be \"everyone\" or \"here\"."),
        "the server's message"
    );
    assert!(selectors::bar(&app).and_then(|bar| bar.error).is_none());
    assert_eq!(
        app.profile_edit
            .form
            .as_ref()
            .expect("form")
            .draft
            .global_name,
        "everyone"
    );
    rig.handle.shutdown().await;
}

#[tokio::test(flavor = "multi_thread")]
async fn mention_write_and_profile_save_do_not_cross() {
    let rig = Rig::start().await;
    rig.open_tab().await;
    rig.edit(ProfileField::Pronouns("she/her".to_owned())).await;
    rig.send(UserAction::Shell(ShellAction::NotificationPrefs(
        NotificationPrefsAction::SetMentionPreference(MentionPreference::PreferNoMention),
    )))
    .await;
    rig.dirty().await;
    rig.profile(ProfileAction::Save).await;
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
    let patches = rig.recorded_patches();
    assert_eq!(patches.len(), 2, "two requests");
    assert!(
        patches
            .iter()
            .any(|line| line["request"].get("mention_flags").is_some()
                && line["request"].get("pronouns").is_none()),
        "the mention write carries only its member"
    );
    assert!(
        patches
            .iter()
            .any(|line| line["request"].get("pronouns").is_some()
                && line["request"].get("mention_flags").is_none()),
        "the profile save carries only its member"
    );
    rig.handle.shutdown().await;
}

#[tokio::test(flavor = "multi_thread")]
async fn log_capture_has_no_content() {
    const BIO: &str = "BIO-MARK-7d1c2e";
    const NAME: &str = "FILE-MARK-4b9a.png";
    let rig = Rig::start().await;
    let bytes = picture(Kind::Avatar, "logged-avatar", "image/png");
    let avatar = rig.pick(1, NAME, "image/png", &bytes);
    let path = rig.dir.path().join("picked").join(NAME);
    rig.open_tab().await;
    rig.edit(ProfileField::Bio(BIO.to_owned())).await;
    rig.edit(ProfileField::Avatar(Some(avatar))).await;
    let app = rig.save_and_settle().await;
    assert_eq!(me(&app).bio.as_deref(), Some(BIO));
    // A failing save too: an unreadable file.
    let missing = file(
        2,
        rig.dir.path().join("picked").join(format!("gone-{NAME}")),
        &format!("gone-{NAME}"),
        "image/png",
        64,
    );
    rig.edit(ProfileField::Bio(format!("{BIO}-again"))).await;
    rig.edit(ProfileField::Avatar(Some(missing))).await;
    rig.dirty().await;
    rig.profile(ProfileAction::Save).await;
    rig.wait_for("the save failed", |app| {
        selectors::bar(app).is_some_and(|bar| !bar.saving && bar.error.is_some())
    })
    .await;
    rig.handle.shutdown().await;

    let text = String::from_utf8_lossy(&logs().lock().unwrap()).into_owned();
    assert!(!text.is_empty(), "the log was captured");
    assert!(!text.contains(BIO), "the bio is in the log");
    assert!(!text.contains("FILE-MARK"), "a file name is in the log");
    assert!(
        !text.contains(path.to_string_lossy().as_ref()),
        "a path is in the log"
    );
    assert!(!text.contains("data:image"), "a data: URI is in the log");
    assert!(!has_base64_run(&text, 120), "a base64 run is in the log");
}

#[tokio::test(flavor = "multi_thread")]
async fn recording_redacts_the_images() {
    const BIO: &str = "Recorded as any text is.";
    let rig = Rig::start().await;
    let avatar_bytes = picture(Kind::Avatar, "recorded-avatar", "image/png");
    let banner_bytes = picture(Kind::Banner, "recorded-banner", "image/png");
    let avatar = rig.pick(1, "recorded-avatar.png", "image/png", &avatar_bytes);
    let banner = rig.pick(2, "recorded-banner.png", "image/png", &banner_bytes);
    rig.open_tab().await;
    rig.edit(ProfileField::Bio(BIO.to_owned())).await;
    rig.edit(ProfileField::Avatar(Some(avatar))).await;
    rig.edit(ProfileField::Banner(Some(banner))).await;
    rig.save_and_settle().await;
    // The recording's writes land when the runtime stops.
    let Rig { handle, dir, .. } = rig;
    handle.shutdown().await;

    let patches = patches_in(dir.path());
    assert_eq!(patches.len(), 1);
    let request = &patches[0]["request"];
    assert_eq!(request["avatar"], "data:image/png;base64,<redacted>");
    assert_eq!(request["banner"], "data:image/png;base64,<redacted>");
    assert_eq!(request["bio"], BIO, "texts are recorded as any text is");
    let text =
        std::fs::read_to_string(dir.path().join("record").join(REST_FILE)).expect("the recording");
    assert!(!text.contains("recorded-avatar.png"), "a file name");
    assert!(!has_base64_run(&text, 120), "an image's bytes");
}
