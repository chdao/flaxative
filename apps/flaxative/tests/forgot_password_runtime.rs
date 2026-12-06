//! "Forgot your password?" (#1350) through the whole runtime and local storage, against the
//! devserver's `forgot_password` scenario (a username instance that sends no email): the
//! recovery kit (the new key shown, then "Done" signs in and the token is filed under the
//! account's user) and an admin's reset link (pasted, checked, the new password set). Nothing
//! here names the live instance.

#![cfg(feature = "devserver")]

use std::path::Path;
use std::sync::Arc;
use std::time::Duration;

use flaxative::{AppSnapshot, Config, Handle, Runtime};
use flaxative_core::notif_settings::Clock;
use flaxative_core::recovery::{KitForm, LinkStep, Page, RecoveryAction};
use flaxative_core::{App, Auth, CoreEvent, UserAction};
use flaxative_platform::{MemoryTokenStore, Paths, TokenStore};
use fluxer_devserver::{DEMO_LOGIN, MFA_CODE, MFA_LOGIN, RECOVERY_KEY, RESET_TOKEN};
use fluxer_proto::Timestamp;
use secrecy::{ExposeSecret, SecretString};
use tokio::sync::mpsc;

const STEP: Duration = Duration::from_secs(30);

struct Rig {
    events: mpsc::Sender<CoreEvent>,
    _applied: mpsc::Receiver<CoreEvent>,
    handle: Handle,
}

impl Rig {
    fn start(home: &Path, tokens: &Arc<MemoryTokenStore>) -> Self {
        let config = Config {
            devserver: Some("forgot_password".to_owned()),
            ..Config::default()
        };
        let (events, applied, handle) = Runtime::new(config, Paths::under(home))
            .with_token_store(Arc::clone(tokens) as Arc<dyn TokenStore>)
            .with_clock(Clock::Fixed(
                Timestamp::from_unix_millis(1_763_100_000_000).expect("a timestamp"),
            ))
            .start();
        Self {
            events,
            _applied: applied,
            handle,
        }
    }

    async fn recovery(&self, action: RecoveryAction) {
        self.events
            .send(CoreEvent::User(UserAction::Recovery(action)))
            .await
            .expect("the runtime is running");
    }

    async fn wait_for(&self, what: &str, condition: impl Fn(&App) -> bool) -> AppSnapshot {
        let mut snapshots = self.handle.snapshots();
        let snapshot = tokio::time::timeout(STEP, snapshots.wait_for(|app| condition(app)))
            .await
            .unwrap_or_else(|_| {
                let app = self.handle.snapshots().borrow().clone();
                panic!(
                    "timed out waiting for: {what}; auth {:?}, recovery {:?}",
                    app.session.auth, app.session.recovery
                )
            })
            .unwrap_or_else(|_| panic!("the runtime stopped while waiting for: {what}"));
        AppSnapshot::clone(&snapshot)
    }
}

/// The login screen on the devserver's instance (the store starts on the configured one and
/// takes the devserver's at its startup load).
fn login_screen(app: &App) -> bool {
    matches!(app.session.auth, Auth::LoggedOut { .. })
        && !app.session.is_restoring()
        && app.session.instance.host_str() == Some("127.0.0.1")
}

fn page(app: &App) -> Option<Page> {
    app.session.recovery.page(app.session.username_sign_in)
}

fn ready(app: &App) -> bool {
    matches!(app.session.auth, Auth::LoggedIn { .. })
        && !app.stale
        && app.session.user_settings.is_some()
}

/// The token the store signed in with.
fn session_token(app: &App) -> String {
    app.session
        .token()
        .expect("signed in")
        .expose_secret()
        .to_owned()
}

#[tokio::test(flavor = "multi_thread")]
async fn the_recovery_kit_shows_the_new_key_then_signs_in() {
    let home = tempfile::tempdir().expect("temp dir");
    let tokens = Arc::new(MemoryTokenStore::new());
    let rig = Rig::start(home.path(), &tokens);
    rig.wait_for("the login screen", login_screen).await;
    rig.recovery(RecoveryAction::Open).await;
    rig.wait_for("the kit's page", |app| {
        login_screen(app) && page(app) == Some(Page::Kit)
    })
    .await;
    rig.recovery(RecoveryAction::SubmitKit(Box::new(KitForm {
        login: DEMO_LOGIN.to_owned(),
        recovery_key: SecretString::from(RECOVERY_KEY),
        password: SecretString::from("a new password"),
    })))
    .await;
    let app = rig
        .wait_for("the new key", |app| app.session.recovery.new_kit.is_some())
        .await;
    let key = app
        .session
        .recovery
        .new_kit
        .as_ref()
        .expect("shown")
        .key()
        .expose_secret()
        .to_owned();
    assert_ne!(key, RECOVERY_KEY);
    // Not signed in, and nothing stored, until "Done".
    assert!(app.session.user().is_none());
    rig.recovery(RecoveryAction::SetKitSaved(true)).await;
    rig.recovery(RecoveryAction::Done).await;
    let app = rig.wait_for("signed in, the live READY", ready).await;
    let token = session_token(&app);
    // The token is in the keyring under the account's user, as after a login.
    let user = app.session.user().expect("signed in").id;
    let instance = &app.session.instance;
    let name = format!(
        "http://{}:{}#{}",
        instance.host_str().expect("a host"),
        instance.port().expect("a port"),
        user.0
    );
    tokio::time::timeout(STEP, async {
        loop {
            if tokens
                .load(&name)
                .expect("the memory store")
                .is_some_and(|stored| stored.expose_secret() == token)
            {
                return;
            }
            tokio::time::sleep(Duration::from_millis(50)).await;
        }
    })
    .await
    .expect("the token is filed under the user");
    rig.handle.shutdown().await;
}

#[tokio::test(flavor = "multi_thread")]
async fn an_admins_reset_link_sets_the_password_and_signs_in() {
    let home = tempfile::tempdir().expect("temp dir");
    let tokens = Arc::new(MemoryTokenStore::new());
    let rig = Rig::start(home.path(), &tokens);
    let app = rig.wait_for("the login screen", login_screen).await;
    let instance = app.session.instance.clone();
    rig.recovery(RecoveryAction::Open).await;
    rig.wait_for("the kit's page", |app| page(app) == Some(Page::Kit))
        .await;
    rig.recovery(RecoveryAction::UseLink).await;
    // Another instance's link is refused here, before anything is sent.
    rig.recovery(RecoveryAction::CheckLink {
        link: SecretString::from(format!(
            "https://elsewhere.example/reset#token={RESET_TOKEN}"
        )),
        others: Vec::new(),
    })
    .await;
    rig.wait_for("the refusal", |app| {
        app.session.recovery.link_error.is_some()
    })
    .await;
    rig.recovery(RecoveryAction::CheckLink {
        link: SecretString::from(format!("{}reset#token={RESET_TOKEN}", instance.as_str())),
        others: Vec::new(),
    })
    .await;
    rig.wait_for("the valid link", |app| {
        app.session.recovery.link_step == LinkStep::Valid
    })
    .await;
    rig.recovery(RecoveryAction::SubmitReset {
        password: SecretString::from("a new password"),
    })
    .await;
    rig.wait_for("signed in, the live READY", ready).await;
    rig.handle.shutdown().await;
}

/// Signs into the kit's page and sends the `mfa` login's recovery: the code step.
async fn mfa_code_step(rig: &Rig) -> url::Url {
    let app = rig.wait_for("the login screen", login_screen).await;
    rig.recovery(RecoveryAction::Open).await;
    rig.wait_for("the kit's page", |app| page(app) == Some(Page::Kit))
        .await;
    rig.recovery(RecoveryAction::SubmitKit(Box::new(KitForm {
        login: MFA_LOGIN.to_owned(),
        recovery_key: SecretString::from(RECOVERY_KEY),
        password: SecretString::from("a new password"),
    })))
    .await;
    rig.wait_for("the code step", |app| {
        matches!(app.session.auth, Auth::AwaitingTotp { .. })
    })
    .await;
    app.session.instance.clone()
}

async fn send_code(rig: &Rig) {
    rig.events
        .send(CoreEvent::User(UserAction::SubmitTotp {
            code: MFA_CODE.to_owned(),
        }))
        .await
        .expect("the runtime is running");
}

#[tokio::test(flavor = "multi_thread")]
async fn a_two_factor_recovery_shows_the_key_after_the_code() {
    let home = tempfile::tempdir().expect("temp dir");
    let tokens = Arc::new(MemoryTokenStore::new());
    let rig = Rig::start(home.path(), &tokens);
    mfa_code_step(&rig).await;
    send_code(&rig).await;
    rig.wait_for("the new key", |app| app.session.recovery.new_kit.is_some())
        .await;
    rig.recovery(RecoveryAction::SetKitSaved(true)).await;
    rig.recovery(RecoveryAction::Done).await;
    rig.wait_for("signed in, the live READY", ready).await;
    rig.handle.shutdown().await;
}

#[tokio::test(flavor = "multi_thread")]
async fn a_kit_changed_before_the_code_goes_back_to_the_form() {
    let home = tempfile::tempdir().expect("temp dir");
    let tokens = Arc::new(MemoryTokenStore::new());
    let rig = Rig::start(home.path(), &tokens);
    let instance = mfa_code_step(&rig).await;
    // The same key used elsewhere meanwhile: the server applied nothing yet, so it works
    // there, and the held recovery no longer can.
    let other = fluxer_api::ApiClient::new(instance, uuid::Uuid::nil());
    other
        .recover_account(&fluxer_proto::RecoverAccountRequest {
            login: DEMO_LOGIN.to_owned(),
            recovery_key: RECOVERY_KEY.to_owned(),
            password: "another password".to_owned(),
        })
        .await
        .expect("the other recovery");
    send_code(&rig).await;
    let app = rig
        .wait_for("back on the kit's page", |app| {
            login_screen(app) && page(app) == Some(Page::Kit)
        })
        .await;
    assert!(app.session.recovery.new_kit.is_none());
    assert!(
        format!("{:?}", app.session.recovery.error).contains("Invalid username or recovery key."),
        "{:?}",
        app.session.recovery.error
    );
    rig.handle.shutdown().await;
}
