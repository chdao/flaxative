//! The account runtime (Settings plan, Task 14; spec §5.3, §8, §9, §13.1) against an in-process
//! `DevServer` playing `fixtures/scenarios/settings.toml`, served from a copy of the fixtures
//! whose discovery says the instance signs in by username (as the owner's does), so that the
//! password change is offered.
//!
//! Every test goes through the whole runtime: the store's actions, the runtime's requests
//! (`account_rt.rs`, `settings_rt.rs`), the devserver's answers and gateway. The keyring is the
//! fake one of `Runtime::with_devserver_session`: a plain file under the test's directory,
//! never the OS keyring. The log of the whole process is captured (one global subscriber for
//! this binary) and, with the `--record` output, searched for every secret a run used. Nothing
//! here needs a display or leaves the loopback interface.

#![cfg(feature = "devserver")]

use std::io::{self, Write};
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex, OnceLock};
use std::time::Duration;

use flaxative::admin_rt::SudoTokens;
use flaxative::desktop_rt::LinkOpener;
use flaxative::record::{GATEWAY_FILE, REST_FILE};
use flaxative::{AppSnapshot, Config, Desktop, Handle, Runtime, VoiceBackend};
use flaxative_audio::NullHost;
use flaxative_core::admin::{SudoAction, SudoAnswer};
use flaxative_core::event::SettingsTab;
use flaxative_core::settings::account::DangerModal;
use flaxative_core::settings::data_requests::{DataRequestAction, RequestKind};
use flaxative_core::settings::security::TotpModal;
use flaxative_core::settings::{
    AccessibilityLocal, AccountAction, AppearanceLocal, LocalChange, PrefsChange, SecurityAction,
    SettingsAction, StreamerKey, Typed,
};
use flaxative_core::{AdminAction, App, Auth, CoreEvent, GatewayState, UserAction};
use flaxative_platform::Paths;
use flaxative_voice::FakeRoom;
use fluxer_api::ApiClient;
use fluxer_devserver::{DEMO_PASSWORD, GatewayControl, SettingsScript};
use fluxer_proto::Theme;
use fluxer_proto::models::{HarvestStatus, UserSettingsPatch};
use secrecy::{ExposeSecret, SecretString};
use serde_json::Value;
use tokio::sync::mpsc;
use uuid::Uuid;

const STEP: Duration = Duration::from_secs(30);
/// The fake keyring's file (`Runtime::with_devserver_session`).
const TOKEN_FILE: &str = "devserver-token";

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

fn log_text() -> String {
    String::from_utf8_lossy(&logs().lock().unwrap()).into_owned()
}

/// The password changes of this binary, one at a time: the order test reads the log lines of
/// its own change.
fn swaps() -> &'static tokio::sync::Mutex<()> {
    static SWAPS: tokio::sync::Mutex<()> = tokio::sync::Mutex::const_new(());
    &SWAPS
}

/// The repository's fixtures, but discovery says the instance signs in by username.
fn username_fixtures() -> &'static Path {
    static DIR: OnceLock<PathBuf> = OnceLock::new();
    DIR.get_or_init(|| {
        let repo = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../fixtures");
        let dir = Path::new(env!("CARGO_TARGET_TMPDIR")).join("account_runtime_fixtures");
        if dir.exists() {
            std::fs::remove_dir_all(&dir).expect("remove the previous copy");
        }
        std::fs::create_dir_all(dir.join("rest")).expect("make the copy");
        for entry in std::fs::read_dir(&repo).expect("the fixtures") {
            let entry = entry.expect("an entry");
            if entry.file_name() != "rest" {
                link(&entry.path(), &dir.join(entry.file_name()));
            }
        }
        for entry in std::fs::read_dir(repo.join("rest")).expect("the REST fixtures") {
            let entry = entry.expect("an entry");
            let target = dir.join("rest").join(entry.file_name());
            if entry.file_name() == "well_known.json" {
                let text = std::fs::read_to_string(entry.path()).expect("the discovery document");
                let mut well_known: Value = serde_json::from_str(&text).expect("JSON");
                well_known["features"]["account_identity"] = Value::from("username");
                std::fs::write(&target, well_known.to_string()).expect("write the copy");
            } else {
                link(&entry.path(), &target);
            }
        }
        dir
    })
}

#[cfg(unix)]
fn link(from: &Path, to: &Path) {
    std::os::unix::fs::symlink(from, to).expect("link a fixture");
}

#[cfg(windows)]
fn link(from: &Path, to: &Path) {
    if from.is_dir() {
        std::os::windows::fs::symlink_dir(from, to).expect("link a fixture folder");
    } else {
        std::fs::copy(from, to).expect("copy a fixture");
    }
}

/// The links the store asked to open.
#[derive(Default)]
struct Links(Mutex<Vec<String>>);

impl LinkOpener for Links {
    fn open(&self, url: &url::Url) {
        self.0.lock().unwrap().push(url.to_string());
    }
}

/// The whole runtime on the `settings` scenario, with the fake keyring, recording into its
/// temporary directory.
struct Rig {
    events: mpsc::Sender<CoreEvent>,
    handle: Handle,
    home: PathBuf,
    record: PathBuf,
    sudo: SudoTokens,
    links: Arc<Links>,
    /// Every event the store applied, in order.
    applied: Arc<Mutex<Vec<CoreEvent>>>,
}

impl Rig {
    async fn start(dir: &Path) -> Rig {
        logs();
        let home = dir.join("home");
        let record = dir.join("record");
        let (room, _room_control) = FakeRoom::new();
        let (host, audio) = NullHost::new();
        let config = Config {
            devserver: Some("settings".to_owned()),
            record: Some(record.clone()),
            ..Config::default()
        };
        let sudo = SudoTokens::new();
        let links = Arc::new(Links::default());
        let (events, mut applied_rx, handle) = Runtime::new(config, Paths::under(&home))
            .with_voice_backend(VoiceBackend::paced_null(room, host, audio))
            .with_devserver_session()
            .with_devserver_fixtures(username_fixtures().to_path_buf())
            .with_sudo_tokens(sudo.clone())
            .with_desktop(
                Desktop::new().with_link_opener(Arc::clone(&links) as Arc<dyn LinkOpener>),
            )
            .start();
        let applied: Arc<Mutex<Vec<CoreEvent>>> = Arc::default();
        {
            let applied = Arc::clone(&applied);
            tokio::spawn(async move {
                while let Some(event) = applied_rx.recv().await {
                    applied.lock().unwrap().push(event);
                }
            });
        }
        Rig {
            events,
            handle,
            home,
            record,
            sudo,
            links,
            applied,
        }
    }

    /// Started and signed in, with the gateway's `READY`.
    async fn signed_in(dir: &Path) -> Rig {
        let rig = Rig::start(dir).await;
        rig.wait_for("login and READY", |app| {
            app.session.user().is_some()
                && matches!(app.session.gateway, GatewayState::Ready { .. })
        })
        .await;
        rig.wait_for("the token in the fake keyring", |_| rig.keyring().is_some())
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

    /// Waits for something outside the store.
    async fn until(&self, what: &str, condition: impl Fn() -> bool) {
        tokio::time::timeout(STEP, async {
            while !condition() {
                tokio::time::sleep(Duration::from_millis(20)).await;
            }
        })
        .await
        .unwrap_or_else(|_| panic!("timed out waiting for: {what}"));
    }

    async fn send(&self, action: UserAction) {
        self.events
            .send(CoreEvent::User(action))
            .await
            .expect("the runtime is running");
    }

    async fn settings(&self, action: SettingsAction) {
        self.send(UserAction::Settings(action)).await;
    }

    async fn account(&self, action: AccountAction) {
        self.settings(SettingsAction::Account(action)).await;
    }

    async fn security(&self, action: SecurityAction) {
        self.settings(SettingsAction::Security(action)).await;
    }

    async fn open(&self, tab: SettingsTab) {
        self.send(UserAction::OpenSettings(Some(tab))).await;
    }

    /// Answers the identity check once it asks.
    async fn answer_sudo(&self, answer: SudoAnswer) {
        self.wait_for("the identity check", |app| app.admin.sudo.prompt.is_some())
            .await;
        self.send(UserAction::Admin(AdminAction::Sudo(SudoAction::Submit(
            answer,
        ))))
        .await;
    }

    async fn answer_password(&self) {
        self.answer_sudo(SudoAnswer::Password(SecretString::from(
            DEMO_PASSWORD.to_owned(),
        )))
        .await;
    }

    /// Answers the identity check with the password if it asks (a sudo token held from an
    /// earlier request answers it by itself), then waits for `done`.
    async fn password_if_asked(&self, what: &str, done: impl Fn(&App) -> bool) -> AppSnapshot {
        let app = self
            .wait_for(what, |app| app.admin.sudo.prompt.is_some() || done(app))
            .await;
        if !done(&app) {
            self.answer_password().await;
        }
        self.wait_for(what, done).await
    }

    /// The fake keyring's content.
    fn keyring(&self) -> Option<String> {
        std::fs::read_to_string(self.keyring_path()).ok()
    }

    fn keyring_path(&self) -> PathBuf {
        Paths::under(&self.home).data_dir.join(TOKEN_FILE)
    }

    fn gateway(&self) -> GatewayControl {
        self.handle.devserver_gateway().expect("the devserver runs")
    }

    fn script(&self) -> SettingsScript {
        self.handle.settings_script().expect("the devserver runs")
    }

    /// "Change password" with `new_password` and the identity check; the new token, read from
    /// the fake keyring once the store says the password changed.
    async fn change_password(&self, new_password: &str) {
        self.open(SettingsTab::AccountSecurity).await;
        self.account(AccountAction::OpenPassword).await;
        self.wait_for("the password modal", |app| {
            app.user_settings.account.password.is_some()
        })
        .await;
        self.account(AccountAction::SubmitPassword {
            new_password: Typed::new(new_password),
            confirm: Typed::new(new_password),
        })
        .await;
        self.password_if_asked("the password changed", |app| {
            app.user_settings.account.password.is_none()
                && app.admin.toast.as_deref() == Some("Password changed")
        })
        .await;
    }

    /// The gateway is live on a connection identified after `before` identifies.
    async fn reidentified(&self, before: usize) {
        let gateway = self.gateway();
        self.until("a new IDENTIFY answered", || gateway.identifies() > before)
            .await;
        self.wait_for("the gateway live again", |app| {
            matches!(app.session.gateway, GatewayState::Ready { .. })
        })
        .await;
        self.until("one live connection", || gateway.live_connections() == 1)
            .await;
    }

    /// A client of the devserver signed in with `token`.
    fn client(&self, app: &App, token: &str) -> ApiClient {
        ApiClient::new(app.session.instance.clone(), Uuid::nil())
            .with_token(SecretString::from(token.to_owned()))
    }

    /// The store never saw the gateway refuse the token.
    fn auth_never_failed(&self) -> bool {
        !self
            .applied
            .lock()
            .unwrap()
            .iter()
            .any(|event| matches!(event, CoreEvent::GatewayState(GatewayState::AuthFailed)))
    }

    /// The recording's REST lines.
    fn rest(&self) -> Vec<Value> {
        std::fs::read_to_string(self.record.join(REST_FILE))
            .unwrap_or_default()
            .lines()
            .map(|line| serde_json::from_str::<Value>(line).expect("a JSON line"))
            .collect()
    }
}

/// Everything the recording under `record` holds, as text.
fn recording(record: &Path) -> String {
    let read = |name: &str| std::fs::read_to_string(record.join(name)).unwrap_or_default();
    format!("{}\n{}", read(REST_FILE), read(GATEWAY_FILE))
}

fn token_of(app: &App) -> String {
    app.session
        .token()
        .expect("a token")
        .expose_secret()
        .to_owned()
}

fn logged_in(app: &App) -> bool {
    matches!(app.session.auth, Auth::LoggedIn { .. })
}

// --- The token swap (spec §8.2) ---------------------------------------------------------------

#[tokio::test(flavor = "multi_thread")]
async fn password_change_swaps_api_keyring_gateway_in_order() {
    let _one = swaps().lock().await;
    let dir = tempfile::tempdir().expect("temp dir");
    let rig = Rig::signed_in(dir.path()).await;
    let app = rig.handle.snapshot();
    let old = token_of(&app);
    assert_eq!(rig.keyring().as_deref(), Some(old.as_str()));
    let identifies = rig.gateway().identifies();
    let log_start = log_text().len();

    rig.change_password("made-up-new-password-1").await;
    rig.reidentified(identifies).await;

    let new = rig.keyring().expect("the new token in the fake keyring");
    assert_ne!(new, old);
    // The store keeps the old token: the new one never reaches it.
    let app = rig.handle.snapshot();
    assert_eq!(token_of(&app), old);
    assert!(logged_in(&app));
    // The old token is refused, the new one taken; the runtime's own requests use it.
    assert!(rig.client(&app, &old).me().await.is_err());
    assert!(rig.client(&app, &new).me().await.is_ok());
    rig.open(SettingsTab::Devices).await;
    rig.wait_for("the session list, fetched with the new token", |app| {
        app.user_settings.security.sessions.value.is_some()
    })
    .await;

    // API client, keyring, gateway, in that order.
    let log = &log_text()[log_start..];
    let at = |line: &str| {
        log.find(line)
            .unwrap_or_else(|| panic!("`{line}` is not in the log"))
    };
    let api = at("password changed: the API client uses the new session token");
    let keyring = at("password changed: the new session token is stored");
    let gateway = at("password changed: the gateway identifies with the new session token");
    assert!(
        api < keyring && keyring < gateway,
        "{api} {keyring} {gateway}"
    );
    rig.handle.shutdown().await;
}

#[tokio::test(flavor = "multi_thread")]
async fn the_gateway_reidentifies_with_the_new_token() {
    let _one = swaps().lock().await;
    let dir = tempfile::tempdir().expect("temp dir");
    let rig = Rig::signed_in(dir.path()).await;
    let identifies = rig.gateway().identifies();

    rig.change_password("made-up-new-password-2").await;
    rig.reidentified(identifies).await;
    // A while later: still signed in, never told of a refused token, one live session.
    tokio::time::sleep(Duration::from_secs(3)).await;
    let app = rig.handle.snapshot();
    assert!(logged_in(&app));
    assert!(matches!(app.session.gateway, GatewayState::Ready { .. }));
    assert!(rig.auth_never_failed());
    assert_eq!(rig.gateway().identifies(), identifies + 1);
    assert_eq!(rig.gateway().live_connections(), 1);
    rig.handle.shutdown().await;
}

#[tokio::test(flavor = "multi_thread")]
async fn keyring_failure_leaves_the_session_alive_and_says_so() {
    let _one = swaps().lock().await;
    let dir = tempfile::tempdir().expect("temp dir");
    let rig = Rig::signed_in(dir.path()).await;
    let old = token_of(&rig.handle.snapshot());
    // The keyring refuses from now on: its entry cannot be written.
    std::fs::remove_file(rig.keyring_path()).expect("remove the entry");
    std::fs::create_dir(rig.keyring_path()).expect("block the entry");
    let identifies = rig.gateway().identifies();
    let log_start = log_text().len();

    rig.change_password("made-up-new-password-3").await;
    rig.reidentified(identifies).await;

    let app = rig.handle.snapshot();
    assert!(logged_in(&app));
    assert!(rig.auth_never_failed());
    assert!(
        rig.client(&app, &old).me().await.is_err(),
        "the server moved on"
    );
    rig.open(SettingsTab::Devices).await;
    rig.wait_for("a request made with the new token", |app| {
        app.user_settings.security.sessions.value.is_some()
    })
    .await;
    let log = &log_text()[log_start..];
    assert!(
        log.contains("the new session token could not be stored in the keyring"),
        "the failure is said"
    );
    assert!(!log.contains("password changed: the new session token is stored"));
    rig.handle.shutdown().await;
}

#[tokio::test(flavor = "multi_thread")]
async fn gateway_failure_reconnects_with_the_new_token() {
    let _one = swaps().lock().await;
    let dir = tempfile::tempdir().expect("temp dir");
    let rig = Rig::signed_in(dir.path()).await;
    let identifies = rig.gateway().identifies();
    rig.change_password("made-up-new-password-4").await;
    rig.reidentified(identifies).await;

    // The network drops the new connection; the session is gone on the server too.
    rig.gateway().drop_connections(false);
    rig.reidentified(identifies + 1).await;
    let app = rig.handle.snapshot();
    assert!(logged_in(&app));
    assert!(rig.auth_never_failed(), "the old token was not tried again");
    rig.handle.shutdown().await;
}

#[tokio::test(flavor = "multi_thread")]
async fn a_restart_after_the_change_needs_no_login() {
    let _one = swaps().lock().await;
    let dir = tempfile::tempdir().expect("temp dir");
    let rig = Rig::signed_in(dir.path()).await;
    let identifies = rig.gateway().identifies();
    rig.change_password("made-up-new-password-5").await;
    rig.reidentified(identifies).await;
    let new = rig.keyring().expect("the new token");
    let app = rig.handle.snapshot();
    assert!(rig.client(&app, &new).me().await.is_ok());
    rig.handle.shutdown().await;

    // The next start reads the fake keyring back: the session starts from the new token,
    // without the login (its devserver is a fresh one, which knows only its first token,
    // so what is checked is the token the store starts with).
    let rig = Rig::start(dir.path()).await;
    let app = rig
        .wait_for("the session restored from the keyring", |app| {
            app.session.token().is_some()
        })
        .await;
    assert_eq!(token_of(&app), new);
    assert!(
        !rig.rest()
            .iter()
            .any(|line| line["path"] == "/api/v1/auth/login"),
        "no login"
    );
    rig.handle.shutdown().await;
}

// --- Two-factor and the sudo token (spec §8.1, §8.5) ---------------------------------------

/// The secret in the set-up modal's `otpauth://` text.
fn setup_secret(app: &App) -> Option<String> {
    match app.user_settings.security.totp.as_ref()? {
        TotpModal::Setup(setup) => {
            let otpauth = setup.otpauth()?.expose_secret().to_owned();
            flaxative_core::settings::security::setup_key(&otpauth).map(str::to_owned)
        }
        TotpModal::Disable(_) => None,
    }
}

fn base32_value(c: char) -> Option<u32> {
    match c {
        'A'..='Z' => Some(c as u32 - 'A' as u32),
        '2'..='7' => Some(c as u32 - '2' as u32 + 26),
        _ => None,
    }
}

#[tokio::test(flavor = "multi_thread")]
async fn totp_secret_is_twenty_random_bytes_base32_and_differs_each_time() {
    let dir = tempfile::tempdir().expect("temp dir");
    let rig = Rig::signed_in(dir.path()).await;
    rig.open(SettingsTab::AccountSecurity).await;
    let mut secrets = Vec::new();
    for _ in 0..3 {
        rig.security(SecurityAction::OpenTotpSetup).await;
        let app = rig
            .wait_for("the secret", |app| setup_secret(app).is_some())
            .await;
        let secret = setup_secret(&app).expect("a secret");
        let otpauth = match app.user_settings.security.totp.as_ref() {
            Some(TotpModal::Setup(setup)) => {
                setup.otpauth().expect("set").expose_secret().to_owned()
            }
            _ => unreachable!(),
        };
        assert!(
            otpauth.starts_with("otpauth://totp/Fluxer:")
                && otpauth.ends_with(&format!("?secret={secret}&issuer=Fluxer")),
            "the original's URL"
        );
        // Base32 of twenty bytes: 32 characters, 160 bits, no padding.
        assert_eq!(secret.len(), 32);
        assert!(secret.chars().all(|c| base32_value(c).is_some()));
        secrets.push(secret);
        rig.security(SecurityAction::CloseTotp).await;
        rig.wait_for("the modal closed", |app| {
            app.user_settings.security.totp.is_none()
        })
        .await;
    }
    secrets.sort();
    secrets.dedup();
    assert_eq!(secrets.len(), 3, "a new secret each time");
    rig.handle.shutdown().await;
}

#[tokio::test(flavor = "multi_thread")]
async fn sudo_token_is_dropped_after_mfa_changes() {
    let dir = tempfile::tempdir().expect("temp dir");
    let rig = Rig::signed_in(dir.path()).await;
    let script = rig.script();
    rig.open(SettingsTab::AccountSecurity).await;

    // Turn on: the runtime's secret, a code computed from it, the identity check.
    rig.security(SecurityAction::OpenTotpSetup).await;
    let app = rig
        .wait_for("the secret", |app| setup_secret(app).is_some())
        .await;
    let secret = setup_secret(&app).expect("a secret");
    let code = fluxer_devserver::totp_code(&secret, script.clock_ms()).expect("a code");
    rig.security(SecurityAction::SubmitTotpCode(Typed::new(code.clone())))
        .await;
    rig.answer_password().await;
    let app = rig
        .wait_for("the backup codes", |app| {
            app.user_settings.security.backup_codes.is_some()
        })
        .await;
    let backup = app
        .user_settings
        .security
        .backup_codes
        .as_ref()
        .expect("shown")
        .codes()
        .backup_codes[0]
        .code
        .expose_secret()
        .to_owned();
    rig.until("the sudo token dropped after turning it on", || {
        !rig.sudo.holds()
    })
    .await;
    rig.security(SecurityAction::CloseBackupCodes).await;
    rig.wait_for("two-factor on", |app| {
        app.session.user().is_some_and(|me| me.mfa_enabled)
    })
    .await;

    // "View codes" through the check, answered with the authenticator: a token is held.
    rig.security(SecurityAction::ViewBackupCodes).await;
    rig.answer_sudo(SudoAnswer::Totp(SecretString::from(code)))
        .await;
    rig.wait_for("the codes again", |app| {
        app.user_settings.security.backup_codes.is_some()
    })
    .await;
    rig.until("a sudo token held", || rig.sudo.holds()).await;
    rig.security(SecurityAction::CloseBackupCodes).await;

    // Turn off with a backup code: the token goes.
    rig.security(SecurityAction::OpenTotpDisable).await;
    rig.wait_for("the turn-off modal", |app| {
        matches!(app.user_settings.security.totp, Some(TotpModal::Disable(_)))
    })
    .await;
    rig.security(SecurityAction::SubmitTotpCode(Typed::new(backup)))
        .await;
    rig.wait_for("two-factor off", |app| {
        app.user_settings.security.totp.is_none()
            && app.session.user().is_some_and(|me| !me.mfa_enabled)
    })
    .await;
    rig.until("the sudo token dropped after turning it off", || {
        !rig.sudo.holds()
    })
    .await;
    rig.handle.shutdown().await;
}

// --- Disable and delete (spec §8.6) ----------------------------------------------------------

#[tokio::test(flavor = "multi_thread")]
async fn disable_and_delete_end_like_log_out() {
    for (open, confirm) in [
        (AccountAction::OpenDisable, AccountAction::ConfirmDisable),
        (AccountAction::OpenDelete, AccountAction::ConfirmDelete),
    ] {
        let dir = tempfile::tempdir().expect("temp dir");
        let rig = Rig::signed_in(dir.path()).await;
        rig.open(SettingsTab::AccountSecurity).await;
        rig.account(open).await;
        rig.wait_for("the modal", |app| {
            matches!(
                app.user_settings.account.danger,
                Some(DangerModal::Disable { .. } | DangerModal::Delete { .. })
            )
        })
        .await;
        rig.account(confirm).await;
        rig.answer_password().await;
        rig.wait_for("signed out", |app| {
            matches!(app.session.auth, Auth::LoggedOut { .. }) && app.session.token().is_none()
        })
        .await;
        // As "Log out": the keyring entry is cleared, the gateway is closed; but no logout
        // request (the server already ended every session).
        rig.until("the keyring entry cleared", || rig.keyring().is_none())
            .await;
        let gateway = rig.gateway();
        rig.until("the gateway closed", || gateway.live_connections() == 0)
            .await;
        assert!(
            !rig.rest()
                .iter()
                .any(|line| line["path"] == "/api/v1/auth/logout"),
            "no logout request"
        );
        rig.handle.shutdown().await;
    }
}

// --- The settings queue (spec §5.3) ------------------------------------------------------------

#[tokio::test(flavor = "multi_thread")]
async fn settings_queue_spacing_is_kept_on_the_wire() {
    let dir = tempfile::tempdir().expect("temp dir");
    let rig = Rig::signed_in(dir.path()).await;
    let patch = |patch: UserSettingsPatch| SettingsAction::Write(Box::new(patch));
    // The scenario's account has no synced preferences yet: a first write stores some (and,
    // as the original, carries no base hash: there is no base).
    rig.settings(SettingsAction::WritePrefs(vec![
        PrefsChange::AlwaysUnderlineLinks(true),
    ]))
    .await;
    rig.wait_for("a stored snapshot", |app| {
        !app.user_settings.queue.busy()
            && app
                .user_settings
                .queue
                .settings()
                .and_then(|settings| settings.synced_preferences())
                .is_some_and(|prefs| !prefs.is_empty())
    })
    .await;
    // Nine changes as fast as they come, plain members and synced-preference members.
    for on in [true, false, true, false] {
        rig.settings(patch(UserSettingsPatch {
            render_embeds: Some(on),
            ..UserSettingsPatch::default()
        }))
        .await;
        rig.settings(SettingsAction::WritePrefs(vec![
            PrefsChange::HideKeyboardHints(on),
        ]))
        .await;
    }
    rig.settings(patch(UserSettingsPatch {
        render_reactions: Some(false),
        ..UserSettingsPatch::default()
    }))
    .await;
    let app = rig
        .wait_for("every write answered", |app| {
            !app.user_settings.queue.busy()
                && app
                    .user_settings
                    .queue
                    .settings()
                    .is_some_and(|settings| !settings.render_reactions())
        })
        .await;
    let settings = app.user_settings.queue.settings().expect("settings");
    assert!(!settings.render_embeds());

    let writes: Vec<Value> = rig
        .rest()
        .into_iter()
        .filter(|line| line["method"] == "PATCH" && line["path"] == "/api/v1/users/@me/settings")
        .collect();
    assert!(writes.len() >= 2);
    assert!(writes.len() < 10, "merged: {} writes", writes.len());
    for write in &writes {
        assert_eq!(write["status"], 200, "{write}");
    }
    // Built on a stored snapshot: the base hash goes along, and the devserver, which checks
    // it against its own snapshot, took it.
    let synced: Vec<&Value> = writes[1..]
        .iter()
        .filter(|write| write["request"].get("synced_preferences").is_some())
        .collect();
    assert!(!synced.is_empty());
    for write in synced {
        assert!(
            write["request"]["synced_preferences_base_hash"]
                .as_str()
                .is_some_and(|hash| hash.len() == 64
                    && hash.chars().all(|c| matches!(c, '0'..='9' | 'a'..='f'))),
            "{write}"
        );
    }
    // One in flight, then at least `SPACING` (500 ms) after the previous send: the answers'
    // times are each a little after their send.
    for pair in writes.windows(2) {
        let gap = pair[1]["at_ms"].as_u64().unwrap() - pair[0]["at_ms"].as_u64().unwrap();
        assert!(gap >= 450, "two writes {gap} ms apart");
    }
    rig.handle.shutdown().await;
}

// --- Local tables (Settings plan Task 5, written since Task 14) --------------------------------

#[tokio::test(flavor = "multi_thread")]
async fn local_tables_survive_a_restart() {
    let dir = tempfile::tempdir().expect("temp dir");
    let rig = Rig::signed_in(dir.path()).await;
    let app = rig.handle.snapshot();
    let local = app.machine.settings.as_ref().expect("loaded");
    // A profile from before the tables: the defaults.
    assert_eq!(*local.appearance, AppearanceLocal::default());
    assert_eq!(*local.accessibility, AccessibilityLocal::default());
    for change in [
        LocalChange::Zoom(130),
        LocalChange::ThemeSync(false),
        LocalChange::LocalTheme(Theme::Coal),
        LocalChange::SyncReducedMotion(false),
        LocalChange::ReducedMotion(true),
        LocalChange::HideBlockedMessages(true),
        LocalChange::Streamer(StreamerKey::HideInviteLinks, false),
    ] {
        rig.settings(SettingsAction::Local(change)).await;
    }
    let app = rig
        .wait_for("the changes", |app| {
            app.machine
                .settings
                .as_ref()
                .is_some_and(|local| !local.streamer.hide_invite_links)
        })
        .await;
    let before = app.machine.settings.as_ref().expect("loaded").clone();
    rig.handle.shutdown().await;

    let rig = Rig::start(dir.path()).await;
    let app = rig
        .wait_for("loaded again", |app| app.machine.settings.is_some())
        .await;
    let after = app.machine.settings.as_ref().expect("loaded");
    assert_eq!(*after.appearance, *before.appearance);
    assert_eq!(after.appearance.zoom, 130);
    assert_eq!(after.appearance.local_theme, Theme::Coal);
    assert!(!after.appearance.theme_sync);
    assert_eq!(*after.accessibility, *before.accessibility);
    assert!(after.chat_local.hide_blocked_messages);
    assert_eq!(*after.streamer, *before.streamer);
    rig.handle.shutdown().await;
}

// --- Secrets (spec §13.1) ----------------------------------------------------------------------

/// Whether `text` holds `secret` as a whole token (not inside a longer run of letters and
/// digits: a six-digit code may be part of a snowflake).
fn holds(text: &str, secret: &str) -> bool {
    text.match_indices(secret).any(|(at, _)| {
        let before = text[..at].chars().next_back();
        let after = text[at + secret.len()..].chars().next();
        !before.is_some_and(|c| c.is_ascii_alphanumeric())
            && !after.is_some_and(|c| c.is_ascii_alphanumeric())
    })
}

#[tokio::test(flavor = "multi_thread")]
async fn log_capture_contains_no_secret_of_the_run() {
    let _one = swaps().lock().await;
    let dir = tempfile::tempdir().expect("temp dir");
    let rig = Rig::signed_in(dir.path()).await;
    let script = rig.script();
    let mut secrets: Vec<String> = Vec::new();
    secrets.push(token_of(&rig.handle.snapshot()));

    // Devices: the session hashes and addresses; sign out every other device.
    rig.open(SettingsTab::Devices).await;
    let app = rig
        .wait_for("the sessions", |app| {
            app.user_settings.security.sessions.value.is_some()
        })
        .await;
    let sessions = serde_json::to_value(
        app.user_settings
            .security
            .sessions
            .value
            .as_ref()
            .expect("listed"),
    )
    .expect("JSON");
    for session in sessions.as_array().expect("a list") {
        secrets.push(session["id_hash"].as_str().expect("a hash").to_owned());
        if let Some(ip) = session["masked_ip"].as_str() {
            secrets.push(ip.to_owned());
        }
        if let Some(city) = session["client_info"]["location"]["city"].as_str() {
            secrets.push(city.to_owned());
        }
    }
    rig.security(SecurityAction::SignOutAllOthers).await;
    rig.security(SecurityAction::ConfirmSignOut).await;
    rig.password_if_asked("one device left", |app| {
        app.user_settings
            .security
            .sessions
            .value
            .as_ref()
            .is_some_and(|sessions| sessions.len() == 1)
    })
    .await;

    // Authorized apps: listed and one revoked.
    rig.open(SettingsTab::AuthorizedApps).await;
    let app = rig
        .wait_for("the apps", |app| {
            app.user_settings.security.authorizations.value.is_some()
        })
        .await;
    let apps = app
        .user_settings
        .security
        .authorizations
        .value
        .clone()
        .expect("listed");
    for authorization in &apps {
        secrets.push(authorization.application.name.clone());
    }
    let first = apps[0].application.id;
    rig.security(SecurityAction::RevokeApp(first)).await;
    rig.security(SecurityAction::ConfirmRevoke).await;
    rig.wait_for("revoked", |app| {
        app.user_settings
            .security
            .authorizations
            .value
            .as_ref()
            .is_some_and(|apps| apps.iter().all(|a| a.application.id != first))
    })
    .await;

    // Account: passkeys listed, a recovery kit.
    rig.open(SettingsTab::AccountSecurity).await;
    let app = rig
        .wait_for("the passkeys and the kit status", |app| {
            app.user_settings.security.passkeys.value.is_some()
                && app.user_settings.account.kit.is_some()
        })
        .await;
    for passkey in app
        .user_settings
        .security
        .passkeys
        .value
        .as_ref()
        .expect("listed")
    {
        secrets.push(passkey.name.clone());
        secrets.push(passkey.id.clone());
    }
    rig.account(AccountAction::CreateKit).await;
    let app = rig
        .password_if_asked("the kit", |app| {
            app.user_settings.account.kit_modal.is_some()
        })
        .await;
    secrets.push(
        app.user_settings
            .account
            .kit_modal
            .as_ref()
            .expect("shown")
            .key()
            .expose_secret()
            .to_owned(),
    );
    rig.account(AccountAction::SetKitSaved(true)).await;
    rig.account(AccountAction::CloseKit).await;

    // Two-factor on and off: the secret, its URL, a code, the backup codes.
    rig.security(SecurityAction::OpenTotpSetup).await;
    let app = rig
        .wait_for("the secret", |app| setup_secret(app).is_some())
        .await;
    let secret = setup_secret(&app).expect("a secret");
    secrets.push(secret.clone());
    let code = fluxer_devserver::totp_code(&secret, script.clock_ms()).expect("a code");
    secrets.push(code.clone());
    rig.security(SecurityAction::SubmitTotpCode(Typed::new(code)))
        .await;
    let app = rig
        .password_if_asked("the backup codes", |app| {
            app.user_settings.security.backup_codes.is_some()
        })
        .await;
    let codes: Vec<String> = app
        .user_settings
        .security
        .backup_codes
        .as_ref()
        .expect("shown")
        .codes()
        .backup_codes
        .iter()
        .map(|code| code.code.expose_secret().to_owned())
        .collect();
    secrets.extend(codes.iter().cloned());
    rig.security(SecurityAction::CloseBackupCodes).await;
    rig.wait_for("two-factor on", |app| {
        app.session.user().is_some_and(|me| me.mfa_enabled)
    })
    .await;
    rig.security(SecurityAction::OpenTotpDisable).await;
    rig.security(SecurityAction::SubmitTotpCode(Typed::new(codes[1].clone())))
        .await;
    rig.wait_for("two-factor off", |app| {
        app.session.user().is_some_and(|me| !me.mfa_enabled)
    })
    .await;

    // Privacy: an export, ready, downloaded (the link goes to the opener only).
    rig.open(SettingsTab::PrivacySafety).await;
    rig.settings(SettingsAction::DataRequest(DataRequestAction::OpenWizard(
        RequestKind::Export,
    )))
    .await;
    rig.settings(SettingsAction::DataRequest(DataRequestAction::Next))
        .await;
    rig.settings(SettingsAction::DataRequest(DataRequestAction::Submit))
        .await;
    rig.wait_for("the export asked for", |app| {
        app.user_settings.data_requests.wizard.is_none()
            && app.user_settings.data_requests.latest.is_some()
    })
    .await;
    script.trigger("harvest-completes").expect("the step");
    // Reopening the page fetches the latest export again.
    rig.send(UserAction::CloseSettings).await;
    rig.open(SettingsTab::PrivacySafety).await;
    rig.wait_for("the export ready", |app| {
        app.user_settings
            .data_requests
            .latest
            .as_ref()
            .is_some_and(|harvest| harvest.status == HarvestStatus::Completed)
    })
    .await;
    rig.settings(SettingsAction::DataRequest(
        DataRequestAction::DownloadExport,
    ))
    .await;
    rig.until("the link opened", || {
        !rig.links.0.lock().unwrap().is_empty()
    })
    .await;
    let link = rig.links.0.lock().unwrap()[0].clone();
    assert!(link.contains("EXAMPLE-DOWNLOAD-TOKEN"), "the export link");
    secrets.push(link.clone());
    secrets.push("EXAMPLE-DOWNLOAD-TOKEN".to_owned());

    // Last, the password and the token it brings.
    let identifies = rig.gateway().identifies();
    rig.change_password("made-up-new-password-6").await;
    rig.reidentified(identifies).await;
    secrets.push("made-up-new-password-6".to_owned());
    secrets.push(rig.keyring().expect("the new token"));
    let record = rig.record.clone();
    rig.handle.shutdown().await;

    let log = log_text();
    let recording = recording(&record);
    assert!(log.contains("password changed"), "the log was captured");
    assert!(
        recording.contains("\"path\":\"/api/v1/") && recording.contains("\"frame\""),
        "the session was recorded"
    );
    for secret in &secrets {
        assert!(!secret.is_empty());
        assert!(!holds(&log, secret), "a secret of the run is in the log");
        assert!(
            !holds(&recording, secret),
            "a secret of the run is in the recording"
        );
    }
    // The identity check's password (the demo account's, which is also its login name, so
    // only as a password).
    for text in [&log, &recording] {
        assert!(!text.contains(&format!("\"password\":\"{DEMO_PASSWORD}\"")));
        assert!(!text.contains(&format!("password={DEMO_PASSWORD}")));
    }
}
