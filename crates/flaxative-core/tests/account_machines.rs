//! The account and security machines (Settings plan, Task 13; spec §8): each modal's rules
//! before any request, the identity check holding and resuming the account's requests, the
//! answers the pages take, and no secret kept longer than its modal or shown by `Debug`.

use flaxative_core::admin::{AdminAction, SudoAction, SudoAnswer};
use flaxative_core::event::SettingsTab;
use flaxative_core::persist::{LocalSettings, PersistResult};
use flaxative_core::selectors::settings_pages::{
    CREATE_RECOVERY_KIT, account_page, devices_page, security_page,
};
use flaxative_core::settings::account::{
    CHANGE_PASSWORD_IN_WEB_APP, DangerModal, NEW_KIT_CONFIRM, PASSWORD_CHANGED, PasswordError,
};
use flaxative_core::settings::security::{
    APPLICATION_ACCESS_REVOKED, BACKUP_CODES_REGENERATED, DEVICE_REVOKED, TOTP_DISABLED,
    TOTP_ENABLED, TotpModal,
};
use flaxative_core::settings::{
    AccountAction, Private, SecurityAction, SettingsAction, SettingsCommand, Typed,
};
use flaxative_core::{
    ApiRequest, ApiResult, App, Auth, CoreConfig, CoreError, CoreEvent, Effect, EffectId,
    PersistOp, UserAction,
};
use fluxer_proto::models::{
    AuthSession, AuthenticatorType, BackupCodes, OAuth2Authorization, Passkey, RecoveryKit,
    RecoveryKitStatus,
};
use fluxer_proto::{GatewayEvent, LoginResponse, ReadyPayload, Snowflake, WellKnown};
use secrecy::{ExposeSecret, SecretString};
use url::Url;
use uuid::Uuid;

const WELL_KNOWN: &str = include_str!("../../../fixtures/rest/well_known.json");
const LOGIN_OK: &str = include_str!("../../../fixtures/rest/login_ok.json");
const READY: &str = include_str!("../../../fixtures/gateway/ready.json");
const SESSIONS: &str = include_str!("../../../fixtures/rest/account/sessions.json");
const PASSKEYS: &str = include_str!("../../../fixtures/rest/account/passkeys.json");
const AUTHORIZATIONS: &str = include_str!("../../../fixtures/rest/account/authorizations.json");
const BACKUP_CODES: &str = include_str!("../../../fixtures/rest/account/backup_codes.json");
const KIT_CREATED: &str = include_str!("../../../fixtures/rest/account/recovery_kit_created.json");
const KIT_STATUS: &str = include_str!("../../../fixtures/rest/account/recovery_kit_status.json");

const NEW_PASSWORD: &str = "EXAMPLE-NEW-PASSWORD";
const OTPAUTH: &str = "otpauth://totp/Fluxer:charlie?secret=EXAMPLETOTPSECRET&issuer=Fluxer";

/// A store logged in after `READY`, on a username instance or an email one.
fn app_on(username_sign_in: bool) -> App {
    let mut app = App::new(CoreConfig::new(
        Url::parse("https://fluxer.forked.io").expect("instance URL"),
    ));
    app.apply(CoreEvent::Persisted(PersistResult::Loaded {
        token: None,
        settings: LocalSettings::new(Uuid::nil(), String::new()),
        cached_ready: None,
    }));
    let mut well_known: WellKnown = serde_json::from_str(WELL_KNOWN).expect("well_known");
    if username_sign_in {
        well_known.features["account_identity"] = "username".into();
    }
    let login: LoginResponse = serde_json::from_str(LOGIN_OK).expect("login_ok");
    app.apply(CoreEvent::User(UserAction::SubmitLogin {
        login: "someone@example.com".to_owned(),
        password: SecretString::from("made up"),
    }));
    app.apply(CoreEvent::Api(ApiResult::Discover(well_known)));
    app.apply(CoreEvent::Api(ApiResult::Login(login)));
    let frame: serde_json::Value = serde_json::from_str(READY).expect("ready fixture");
    let ready: ReadyPayload = serde_json::from_value(frame["d"].clone()).expect("ready");
    app.apply(CoreEvent::Gateway(GatewayEvent::Ready(Box::new(ready))));
    app
}

fn app() -> App {
    app_on(true)
}

fn account(app: &mut App, action: AccountAction) -> Vec<Effect> {
    app.apply(CoreEvent::User(UserAction::Settings(
        SettingsAction::Account(action),
    )))
}

fn security(app: &mut App, action: SecurityAction) -> Vec<Effect> {
    app.apply(CoreEvent::User(UserAction::Settings(
        SettingsAction::Security(action),
    )))
}

fn answer(app: &mut App, result: ApiResult) -> Vec<Effect> {
    app.apply(CoreEvent::Api(result))
}

fn open_tab(app: &mut App, tab: SettingsTab) -> Vec<Effect> {
    app.apply(CoreEvent::User(UserAction::OpenSettings(Some(tab))))
}

fn requests(effects: &[Effect]) -> Vec<(EffectId, &ApiRequest)> {
    effects
        .iter()
        .filter_map(|effect| match effect {
            Effect::Api { id, req } => Some((*id, req)),
            _ => None,
        })
        .collect()
}

fn only_request(effects: &[Effect]) -> (EffectId, &ApiRequest) {
    let sent = requests(effects);
    assert_eq!(sent.len(), 1, "one request: {effects:?}");
    sent[0]
}

fn commands(effects: &[Effect]) -> Vec<&SettingsCommand> {
    effects
        .iter()
        .filter_map(|effect| match effect {
            Effect::Settings(command) => Some(command),
            _ => None,
        })
        .collect()
}

fn refused(app: &mut App, id: EffectId, error: CoreError) -> Vec<Effect> {
    app.apply(CoreEvent::EffectFailed { id, error })
}

fn sudo_required() -> CoreError {
    CoreError::Http {
        status: 403,
        code: Some(fluxer_proto::errors::SUDO_MODE_REQUIRED.to_owned()),
        message: "Sudo mode required".to_owned(),
    }
}

fn refusal(code: &str, message: &str) -> CoreError {
    CoreError::Http {
        status: 400,
        code: Some(code.to_owned()),
        message: message.to_owned(),
    }
}

fn verify(app: &mut App, answer: SudoAnswer) -> Vec<Effect> {
    app.apply(CoreEvent::User(UserAction::Admin(AdminAction::Sudo(
        SudoAction::Submit(answer),
    ))))
}

fn password(text: &str) -> SudoAnswer {
    SudoAnswer::Password(SecretString::from(text.to_owned()))
}

fn submit_password(app: &mut App, new_password: &str, confirm: &str) -> Vec<Effect> {
    account(
        app,
        AccountAction::SubmitPassword {
            new_password: Typed::new(new_password),
            confirm: Typed::new(confirm),
        },
    )
}

fn sessions() -> Vec<AuthSession> {
    serde_json::from_str(SESSIONS).expect("sessions fixture")
}

fn passkeys() -> Vec<Passkey> {
    serde_json::from_str(PASSKEYS).expect("passkeys fixture")
}

fn authorizations() -> Vec<OAuth2Authorization> {
    serde_json::from_str(AUTHORIZATIONS).expect("authorizations fixture")
}

fn backup_codes() -> BackupCodes {
    serde_json::from_str(BACKUP_CODES).expect("backup codes fixture")
}

fn kit_status(has_recovery_kit: bool) -> RecoveryKitStatus {
    if has_recovery_kit {
        serde_json::from_str(KIT_STATUS).expect("kit status fixture")
    } else {
        RecoveryKitStatus {
            has_recovery_kit: false,
            created_at: None,
        }
    }
}

fn with_totp(app: &mut App) {
    let mut user = app.session.user().expect("logged in").clone();
    user.mfa_enabled = true;
    user.authenticator_types = vec![AuthenticatorType::Totp];
    app.apply(CoreEvent::Gateway(GatewayEvent::UserUpdate(Box::new(user))));
}

fn state_text(app: &App) -> String {
    format!(
        "{:?} {:?} {:?}",
        app.user_settings, app.admin.sudo, app.session
    )
}

#[test]
fn password_modal_validates_length_and_match_before_any_request() {
    let mut app = app();
    account(&mut app, AccountAction::OpenPassword);
    assert!(app.user_settings.account.password.is_some());

    let effects = submit_password(&mut app, "short", "short");
    assert!(requests(&effects).is_empty());
    let modal = app.user_settings.account.password.as_ref().expect("open");
    assert_eq!(modal.error, Some(PasswordError::Length));
    assert!(!modal.submitting);

    let long = "x".repeat(257);
    assert!(requests(&submit_password(&mut app, &long, &long)).is_empty());

    let effects = submit_password(&mut app, NEW_PASSWORD, "EXAMPLE-OTHER-PASSWORD");
    assert!(requests(&effects).is_empty());
    let modal = app.user_settings.account.password.as_ref().expect("open");
    assert_eq!(modal.error, Some(PasswordError::Mismatch));
    assert_eq!(
        modal.error.as_ref().map(PasswordError::text),
        Some("The passwords don't match.")
    );

    let effects = submit_password(&mut app, NEW_PASSWORD, NEW_PASSWORD);
    match only_request(&effects).1 {
        ApiRequest::ChangePassword {
            new_password,
            sudo: None,
        } => assert_eq!(new_password.expose_secret(), NEW_PASSWORD),
        other => panic!("not the password change: {other:?}"),
    }
    let modal = app.user_settings.account.password.as_ref().expect("open");
    assert!(modal.submitting && modal.error.is_none());
    // A second press while it is on its way sends nothing.
    assert!(requests(&submit_password(&mut app, NEW_PASSWORD, NEW_PASSWORD)).is_empty());
}

#[test]
fn password_request_is_held_by_sudo_and_resumed() {
    let mut app = app();
    account(&mut app, AccountAction::OpenPassword);
    let (id, _) = only_request(&submit_password(&mut app, NEW_PASSWORD, NEW_PASSWORD));
    refused(&mut app, id, sudo_required());
    assert!(app.admin.sudo.prompt.is_some(), "the identity check asks");
    assert!(
        app.user_settings
            .account
            .password
            .as_ref()
            .is_some_and(|modal| modal.submitting),
        "the modal waits"
    );

    let effects = verify(&mut app, password("EXAMPLE-PASSWORD"));
    match only_request(&effects).1 {
        ApiRequest::ChangePassword {
            new_password,
            sudo: Some(SudoAnswer::Password(answer)),
        } => {
            assert_eq!(new_password.expose_secret(), NEW_PASSWORD);
            assert_eq!(answer.expose_secret(), "EXAMPLE-PASSWORD");
        }
        other => panic!("not resumed with the answer: {other:?}"),
    }
    answer(&mut app, ApiResult::PasswordChanged);
    assert!(app.admin.sudo.prompt.is_none());
    assert!(app.user_settings.account.password.is_none(), "closed");
    assert_eq!(app.admin.toast.as_deref(), Some(PASSWORD_CHANGED));
}

#[test]
fn password_changed_result_carries_no_token() {
    let mut app = app();
    account(&mut app, AccountAction::OpenPassword);
    let (id, _) = only_request(&submit_password(&mut app, NEW_PASSWORD, NEW_PASSWORD));
    let effects = answer(&mut app, ApiResult::PasswordChanged);
    // The token swap is the runtime's: the store neither connects, saves a token nor logs out.
    assert!(
        !effects.iter().any(|effect| matches!(
            effect,
            Effect::ConnectGateway { .. }
                | Effect::DisconnectGateway
                | Effect::Persist(PersistOp::SaveToken(_) | PersistOp::ClearToken)
        )),
        "{effects:?}"
    );
    assert!(matches!(app.session.auth, Auth::LoggedIn { .. }));
    // Nothing kept the new password once the request went through.
    assert_eq!(app.admin.sudo.kept_requests().count(), 0);
    assert!(!state_text(&app).contains(NEW_PASSWORD));
    // A late failure of the finished request changes nothing.
    refused(&mut app, id, sudo_required());
    assert!(app.admin.sudo.prompt.is_none());
}

#[test]
fn password_changed_drops_the_kit_status_and_offers_a_new_one() {
    let mut app = app();
    answer(&mut app, ApiResult::RecoveryKitStatus(kit_status(true)));
    let page = account_page(&app).expect("page");
    let kit = page.kit.expect("kit row");
    assert!(!kit.missing);
    assert_eq!(kit.button, NEW_KIT_CONFIRM);
    assert!(!page.kit_reminder);

    account(&mut app, AccountAction::DismissKitReminder);
    account(&mut app, AccountAction::OpenPassword);
    submit_password(&mut app, NEW_PASSWORD, NEW_PASSWORD);
    answer(&mut app, ApiResult::PasswordChanged);

    let page = account_page(&app).expect("page");
    let kit = page.kit.expect("kit row");
    assert!(kit.missing, "the server deleted the kit");
    assert_eq!(kit.button, CREATE_RECOVERY_KIT);
    assert!(page.kit_reminder, "the alert offers a new one");
    // Without a kit, the row creates one at once.
    let effects = account(&mut app, AccountAction::CreateKit);
    assert!(matches!(
        only_request(&effects).1,
        ApiRequest::CreateRecoveryKit { sudo: None }
    ));
}

#[test]
fn email_identity_instance_offers_no_change() {
    let mut app = app_on(false);
    let page = account_page(&app).expect("page");
    assert!(!page.username_sign_in);
    assert!(!page.can_change_password);
    assert_eq!(page.password_sentence, Some(CHANGE_PASSWORD_IN_WEB_APP));
    assert!(page.kit.is_none() && !page.kit_reminder);
    assert_eq!(page.email.as_deref(), Some("charlie@example.com"));

    assert!(account(&mut app, AccountAction::OpenPassword).is_empty());
    assert!(app.user_settings.account.password.is_none());
    assert!(requests(&submit_password(&mut app, NEW_PASSWORD, NEW_PASSWORD)).is_empty());
    assert!(requests(&account(&mut app, AccountAction::CreateKit)).is_empty());
    // The kit's status is not asked for.
    let effects = open_tab(&mut app, SettingsTab::AccountSecurity);
    assert!(
        !requests(&effects)
            .iter()
            .any(|(_, req)| matches!(req, ApiRequest::FetchRecoveryKitStatus))
    );

    // A username instance hides the email row.
    let other = app_on(true);
    let page = account_page(&other).expect("page");
    assert!(page.can_change_password && page.password_sentence.is_none());
    assert!(page.email.is_none());
}

#[test]
fn recovery_key_lives_only_in_the_open_modal() {
    let mut app = app();
    let effects = open_tab(&mut app, SettingsTab::AccountSecurity);
    assert!(
        requests(&effects)
            .iter()
            .any(|(_, req)| matches!(req, ApiRequest::FetchRecoveryKitStatus))
    );
    answer(&mut app, ApiResult::RecoveryKitStatus(kit_status(false)));
    let effects = account(&mut app, AccountAction::CreateKitFromReminder);
    assert!(matches!(
        only_request(&effects).1,
        ApiRequest::CreateRecoveryKit { .. }
    ));
    let kit: RecoveryKit = serde_json::from_str(KIT_CREATED).expect("kit fixture");
    answer(&mut app, ApiResult::RecoveryKitCreated(kit));

    let modal = app.user_settings.account.kit_modal.as_ref().expect("shown");
    assert_eq!(modal.key().expose_secret(), "EXAMPLE-RECOVERY-KEY");
    assert!(!modal.saved);
    assert!(!state_text(&app).contains("EXAMPLE-RECOVERY-KEY"));
    let page = account_page(&app).expect("page");
    assert!(!page.kit.expect("row").missing && !page.kit_reminder);

    // Not without the tick.
    account(&mut app, AccountAction::CloseKit);
    assert!(app.user_settings.account.kit_modal.is_some());
    account(&mut app, AccountAction::SetKitSaved(true));
    account(&mut app, AccountAction::CloseKit);
    assert!(app.user_settings.account.kit_modal.is_none(), "dropped");
}

#[test]
fn new_kit_asks_first() {
    let mut app = app();
    answer(&mut app, ApiResult::RecoveryKitStatus(kit_status(true)));
    assert!(requests(&account(&mut app, AccountAction::CreateKit)).is_empty());
    assert!(app.user_settings.account.kit_confirm);
    account(&mut app, AccountAction::CancelNewKit);
    assert!(!app.user_settings.account.kit_confirm);
    assert!(requests(&account(&mut app, AccountAction::ConfirmNewKit)).is_empty());

    account(&mut app, AccountAction::CreateKit);
    let effects = account(&mut app, AccountAction::ConfirmNewKit);
    let (id, req) = only_request(&effects);
    assert!(matches!(req, ApiRequest::CreateRecoveryKit { sudo: None }));
    // The identity check comes after the confirm.
    refused(&mut app, id, sudo_required());
    assert!(app.admin.sudo.prompt.is_some());
}

#[test]
fn devices_fetched_on_open_and_after_logout() {
    let mut app = app();
    let effects = open_tab(&mut app, SettingsTab::Devices);
    assert!(matches!(
        only_request(&effects).1,
        ApiRequest::FetchSessions
    ));
    assert!(devices_page(&app).loading);
    answer(&mut app, ApiResult::Sessions(sessions()));
    let page = devices_page(&app);
    assert!(page.current.is_some_and(|session| session.current));
    assert_eq!(page.others.len(), 2);
    assert!(page.sign_out_all);

    security(
        &mut app,
        SecurityAction::SignOutSession(Private("EXAMPLE-SESSION-HASH-2".to_owned())),
    );
    let effects = security(&mut app, SecurityAction::ConfirmSignOut);
    assert!(matches!(
        only_request(&effects).1,
        ApiRequest::LogoutSessions { .. }
    ));
    let effects = answer(&mut app, ApiResult::SessionsLoggedOut);
    assert!(matches!(
        only_request(&effects).1,
        ApiRequest::FetchSessions
    ));
    assert_eq!(app.admin.toast.as_deref(), Some(DEVICE_REVOKED));
    assert!(app.user_settings.security.sign_out.is_none());

    // A failed fetch shows the slate, and "Try again" fetches again.
    let (id, _) = only_request(&effects);
    refused(&mut app, id, CoreError::Network("offline".to_owned()));
    assert!(devices_page(&app).failed);
    let effects = security(&mut app, SecurityAction::RefreshSessions);
    assert!(matches!(
        only_request(&effects).1,
        ApiRequest::FetchSessions
    ));
}

#[test]
fn sign_out_all_others_sends_every_hash_but_the_current() {
    let mut app = app();
    open_tab(&mut app, SettingsTab::Devices);
    answer(&mut app, ApiResult::Sessions(sessions()));

    // The current device cannot be ticked.
    security(
        &mut app,
        SecurityAction::ToggleSession(Private("EXAMPLE-SESSION-HASH-1".to_owned())),
    );
    assert_eq!(devices_page(&app).selected, 0);
    security(
        &mut app,
        SecurityAction::ToggleSession(Private("EXAMPLE-SESSION-HASH-3".to_owned())),
    );
    assert_eq!(devices_page(&app).selected, 1);

    let effects = security(&mut app, SecurityAction::SignOutAllOthers);
    assert!(requests(&effects).is_empty(), "asks first");
    let effects = security(&mut app, SecurityAction::ConfirmSignOut);
    match only_request(&effects).1 {
        ApiRequest::LogoutSessions {
            session_id_hashes: Private(hashes),
            sudo: None,
        } => assert_eq!(
            hashes,
            &[
                "EXAMPLE-SESSION-HASH-2".to_owned(),
                "EXAMPLE-SESSION-HASH-3".to_owned()
            ]
        ),
        other => panic!("not the sign-out: {other:?}"),
    }
}

#[test]
fn totp_setup_asks_the_runtime_for_a_secret_and_never_stores_it() {
    let mut app = app();
    let effects = security(&mut app, SecurityAction::OpenTotpSetup);
    assert!(requests(&effects).is_empty());
    match commands(&effects).as_slice() {
        [
            SettingsCommand::PrepareTotpSecret {
                issuer,
                account: Private(account),
            },
        ] => {
            assert_eq!(issuer, "Fluxer");
            // `user.email ?? user.tag`.
            assert_eq!(account, "charlie@example.com");
        }
        other => panic!("not the secret request: {other:?}"),
    }
    // No code is sent before the runtime answered.
    assert!(
        requests(&security(
            &mut app,
            SecurityAction::SubmitTotpCode(Typed::new("123456"))
        ))
        .is_empty()
    );

    answer(
        &mut app,
        ApiResult::TotpSecretPrepared {
            otpauth: SecretString::from(OTPAUTH),
        },
    );
    let Some(TotpModal::Setup(setup)) = &app.user_settings.security.totp else {
        panic!("the set-up modal");
    };
    assert_eq!(
        setup.otpauth().map(|text| text.expose_secret()),
        Some(OTPAUTH)
    );
    assert!(!state_text(&app).contains("EXAMPLETOTPSECRET"));

    let effects = security(&mut app, SecurityAction::CloseTotp);
    assert!(matches!(
        commands(&effects).as_slice(),
        [SettingsCommand::ForgetTotpSecret]
    ));
    assert!(app.user_settings.security.totp.is_none());

    // An answer after the modal closed is not kept, and the runtime forgets it again.
    let effects = answer(
        &mut app,
        ApiResult::TotpSecretPrepared {
            otpauth: SecretString::from(OTPAUTH),
        },
    );
    assert!(app.user_settings.security.totp.is_none());
    assert!(matches!(
        commands(&effects).as_slice(),
        [SettingsCommand::ForgetTotpSecret]
    ));
}

#[test]
fn totp_enabled_shows_backup_codes_once_and_drops_the_sudo_token() {
    let mut app = app();
    security(&mut app, SecurityAction::OpenTotpSetup);
    answer(
        &mut app,
        ApiResult::TotpSecretPrepared {
            otpauth: SecretString::from(OTPAUTH),
        },
    );
    let effects = security(
        &mut app,
        SecurityAction::SubmitTotpCode(Typed::new("123 456")),
    );
    let (id, req) = only_request(&effects);
    match req {
        ApiRequest::EnableTotp { code, sudo: None } => assert_eq!(code.expose_secret(), "123456"),
        other => panic!("not the enable: {other:?}"),
    }
    // A wrong code keeps the modal for another try.
    refused(&mut app, id, refusal("INVALID_CODE", "Invalid code."));
    let Some(TotpModal::Setup(setup)) = &app.user_settings.security.totp else {
        panic!("still open");
    };
    assert_eq!(setup.form.error.as_deref(), Some("Invalid code."));
    assert!(!setup.form.submitting);

    security(
        &mut app,
        SecurityAction::SubmitTotpCode(Typed::new("654321")),
    );
    let effects = answer(&mut app, ApiResult::TotpEnabled(backup_codes()));
    let commands = commands(&effects);
    assert!(commands.contains(&&SettingsCommand::DropSudoToken));
    assert!(commands.contains(&&SettingsCommand::ForgetTotpSecret));
    assert!(app.user_settings.security.totp.is_none());
    assert_eq!(app.admin.toast.as_deref(), Some(TOTP_ENABLED));
    let modal = app
        .user_settings
        .security
        .backup_codes
        .as_ref()
        .expect("the codes, shown");
    assert_eq!(modal.codes().backup_codes.len(), 10);
    assert!(!state_text(&app).contains("test-0001"));
    security(&mut app, SecurityAction::CloseBackupCodes);
    assert!(app.user_settings.security.backup_codes.is_none(), "dropped");
}

#[test]
fn totp_disable_sends_the_code_as_proof() {
    let mut app = app();
    // Not offered while the account has no authenticator app.
    security(&mut app, SecurityAction::OpenTotpDisable);
    assert!(app.user_settings.security.totp.is_none());
    with_totp(&mut app);
    assert!(security_page(&app).expect("page").totp_on);
    // Nor set-up while it has one.
    assert!(commands(&security(&mut app, SecurityAction::OpenTotpSetup)).is_empty());

    security(&mut app, SecurityAction::OpenTotpDisable);
    let effects = security(
        &mut app,
        SecurityAction::SubmitTotpCode(Typed::new("123 456")),
    );
    let (id, req) = only_request(&effects);
    match req {
        ApiRequest::DisableTotp { code, sudo: None } => {
            assert_eq!(code.expose_secret(), "123456");
        }
        other => panic!("not the disable: {other:?}"),
    }
    // Either refusal of a wrong code keeps the modal: the route's own, and the identity
    // check's (the handler copies `code` into `mfa_code`).
    refused(&mut app, id, refusal("INVALID_CODE", "Invalid code."));
    let Some(TotpModal::Disable(form)) = &app.user_settings.security.totp else {
        panic!("still open");
    };
    assert!(form.error.is_some() && !form.submitting);
    let (id, _) = only_request(&security(
        &mut app,
        SecurityAction::SubmitTotpCode(Typed::new("111111")),
    ));
    refused(&mut app, id, refusal("INVALID_MFA_CODE", ""));
    let Some(TotpModal::Disable(form)) = &app.user_settings.security.totp else {
        panic!("still open");
    };
    assert_eq!(form.error.as_deref(), Some("Invalid code."));

    // An empty field sends nothing.
    assert!(
        requests(&security(
            &mut app,
            SecurityAction::SubmitTotpCode(Typed::new(" "))
        ))
        .is_empty()
    );

    security(
        &mut app,
        SecurityAction::SubmitTotpCode(Typed::new("test-0001")),
    );
    let effects = answer(&mut app, ApiResult::TotpDisabled);
    assert_eq!(commands(&effects), vec![&SettingsCommand::DropSudoToken]);
    assert!(app.user_settings.security.totp.is_none());
    assert_eq!(app.admin.toast.as_deref(), Some(TOTP_DISABLED));
}

#[test]
fn backup_codes_view_and_regenerate() {
    let mut app = app();
    with_totp(&mut app);
    let effects = security(&mut app, SecurityAction::ViewBackupCodes);
    let (id, req) = only_request(&effects);
    assert!(matches!(
        req,
        ApiRequest::FetchBackupCodes {
            regenerate: false,
            sudo: None
        }
    ));
    // Held by the identity check (an authenticator code here), then resumed.
    refused(&mut app, id, sudo_required());
    let effects = verify(
        &mut app,
        SudoAnswer::Totp(SecretString::from("123456".to_owned())),
    );
    assert!(matches!(
        only_request(&effects).1,
        ApiRequest::FetchBackupCodes {
            regenerate: false,
            sudo: Some(SudoAnswer::Totp(_))
        }
    ));
    answer(&mut app, ApiResult::BackupCodes(backup_codes()));
    assert!(app.user_settings.security.backup_codes.is_some());
    assert_eq!(app.admin.toast, None);

    assert!(requests(&security(&mut app, SecurityAction::RegenerateBackupCodes)).is_empty());
    security(&mut app, SecurityAction::CancelRegenerateBackupCodes);
    assert!(
        requests(&security(
            &mut app,
            SecurityAction::ConfirmRegenerateBackupCodes
        ))
        .is_empty()
    );
    security(&mut app, SecurityAction::RegenerateBackupCodes);
    let effects = security(&mut app, SecurityAction::ConfirmRegenerateBackupCodes);
    assert!(matches!(
        only_request(&effects).1,
        ApiRequest::FetchBackupCodes {
            regenerate: true,
            ..
        }
    ));
    answer(&mut app, ApiResult::BackupCodes(backup_codes()));
    assert_eq!(app.admin.toast.as_deref(), Some(BACKUP_CODES_REGENERATED));
    let modal = app
        .user_settings
        .security
        .backup_codes
        .as_ref()
        .expect("shown");
    assert!(!modal.regenerate_confirm);
}

#[test]
fn passkeys_rename_and_delete_behind_sudo() {
    let mut app = app();
    let effects = open_tab(&mut app, SettingsTab::AccountSecurity);
    assert!(
        requests(&effects)
            .iter()
            .any(|(_, req)| matches!(req, ApiRequest::FetchPasskeys))
    );
    answer(&mut app, ApiResult::Passkeys(passkeys()));
    assert_eq!(security_page(&app).expect("page").passkeys.len(), 2);

    let first = Private("EXAMPLE-CREDENTIAL-ID-1".to_owned());
    security(&mut app, SecurityAction::RenamePasskey(first.clone()));
    let effects = security(
        &mut app,
        SecurityAction::SubmitPasskeyName(Private("   ".to_owned())),
    );
    assert!(requests(&effects).is_empty());
    assert!(
        app.user_settings
            .security
            .passkey_rename
            .as_ref()
            .is_some_and(|rename| rename.error.is_some())
    );
    let effects = security(
        &mut app,
        SecurityAction::SubmitPasskeyName(Private(" Example renamed key ".to_owned())),
    );
    let (id, req) = only_request(&effects);
    match req {
        ApiRequest::RenamePasskey {
            id,
            name,
            sudo: None,
        } => {
            assert_eq!(id, &first);
            assert_eq!(name.0, "Example renamed key");
        }
        other => panic!("not the rename: {other:?}"),
    }
    refused(&mut app, id, sudo_required());
    let effects = verify(&mut app, password("EXAMPLE-PASSWORD"));
    assert!(matches!(
        only_request(&effects).1,
        ApiRequest::RenamePasskey { sudo: Some(_), .. }
    ));
    answer(&mut app, ApiResult::PasskeyRenamed { id: first.clone() });
    assert!(app.user_settings.security.passkey_rename.is_none());
    let names: Vec<String> = security_page(&app)
        .expect("page")
        .passkeys
        .iter()
        .map(|passkey| passkey.name.clone())
        .collect();
    assert_eq!(names, ["Example renamed key", "Example phone"]);

    // Delete asks first; the identity check comes after the confirm.
    assert!(
        requests(&security(
            &mut app,
            SecurityAction::DeletePasskey(first.clone())
        ))
        .is_empty()
    );
    let effects = security(&mut app, SecurityAction::ConfirmDeletePasskey);
    let (id, req) = only_request(&effects);
    assert!(matches!(req, ApiRequest::DeletePasskey { sudo: None, .. }));
    refused(&mut app, id, sudo_required());
    assert!(app.admin.sudo.prompt.is_some());
    verify(&mut app, password("EXAMPLE-PASSWORD"));
    answer(&mut app, ApiResult::PasskeyDeleted { id: first });
    assert!(app.user_settings.security.passkey_delete.is_none());
    assert_eq!(security_page(&app).expect("page").passkeys.len(), 1);
}

#[test]
fn revoke_one_and_all_authorizations() {
    let mut app = app();
    let effects = open_tab(&mut app, SettingsTab::AuthorizedApps);
    assert!(matches!(
        only_request(&effects).1,
        ApiRequest::FetchAuthorizations
    ));
    answer(&mut app, ApiResult::Authorizations(authorizations()));
    let first = Snowflake(1_533_494_601_170_563_080);
    let second = Snowflake(1_533_494_601_170_563_081);

    assert!(requests(&security(&mut app, SecurityAction::RevokeApp(first))).is_empty());
    let effects = security(&mut app, SecurityAction::ConfirmRevoke);
    match only_request(&effects).1 {
        ApiRequest::RevokeAuthorizations { application_ids } => {
            assert_eq!(application_ids, &[first]);
        }
        other => panic!("not the revoke: {other:?}"),
    }
    answer(
        &mut app,
        ApiResult::AuthorizationsRevoked {
            application_ids: vec![first],
        },
    );
    assert_eq!(app.admin.toast.as_deref(), Some(APPLICATION_ACCESS_REVOKED));
    let left = app
        .user_settings
        .security
        .authorizations
        .value
        .as_ref()
        .expect("listed");
    assert_eq!(left.len(), 1);

    assert!(requests(&security(&mut app, SecurityAction::RevokeAllApps)).is_empty());
    let effects = security(&mut app, SecurityAction::ConfirmRevoke);
    match only_request(&effects).1 {
        ApiRequest::RevokeAuthorizations { application_ids } => {
            assert_eq!(application_ids, &[second]);
        }
        other => panic!("not the revoke: {other:?}"),
    }
    // No identity check on this route: a refusal is shown and the confirm closes.
    let (id, _) = only_request(&effects);
    refused(
        &mut app,
        id,
        refusal("UNKNOWN_APPLICATION", "Unknown application"),
    );
    assert!(app.user_settings.security.revoke.is_none());
    assert_eq!(app.admin.toast.as_deref(), Some("Unknown application"));
}

#[test]
fn disable_then_logged_out_state() {
    let mut app = app();
    let effects = account(&mut app, AccountAction::OpenDisable);
    assert!(effects.is_empty(), "nothing before the confirm");
    let effects = account(&mut app, AccountAction::ConfirmDisable);
    let (id, req) = only_request(&effects);
    assert!(matches!(req, ApiRequest::DisableAccount { sudo: None }));
    refused(&mut app, id, sudo_required());
    verify(&mut app, password("EXAMPLE-PASSWORD"));

    let effects = answer(&mut app, ApiResult::AccountDisabled);
    assert!(matches!(app.session.auth, Auth::LoggedOut { error: None }));
    assert!(
        effects
            .iter()
            .any(|effect| matches!(effect, Effect::DisconnectGateway))
    );
    assert!(
        effects
            .iter()
            .any(|effect| matches!(effect, Effect::Persist(PersistOp::ClearToken)))
    );
    // The session is already revoked: no logout request.
    assert!(requests(&effects).is_empty());
    assert!(app.user_settings.account.danger.is_none());
    assert!(app.admin.sudo.prompt.is_none());
}

#[test]
fn delete_refused_locally_for_an_owner_with_the_guild_names() {
    let mut app = app();
    let effects = account(&mut app, AccountAction::OpenDelete);
    assert!(effects.is_empty());
    match &app.user_settings.account.danger {
        Some(DangerModal::OwnsCommunities(guilds)) => {
            let names: Vec<&str> = guilds.iter().map(|guild| guild.name.as_str()).collect();
            assert_eq!(names, ["Forked"]);
        }
        other => panic!("not the warning: {other:?}"),
    }
    assert!(requests(&account(&mut app, AccountAction::ConfirmDelete)).is_empty());
    account(&mut app, AccountAction::CloseDanger);
    assert!(app.user_settings.account.danger.is_none());
}

#[test]
fn delete_sends_nothing_before_the_last_confirm() {
    let mut app = app();
    app.apply(CoreEvent::Gateway(GatewayEvent::GuildDelete {
        id: Snowflake(1_554_245_914_976_059_392),
        unavailable: false,
    }));
    let effects = account(&mut app, AccountAction::OpenDelete);
    assert!(effects.is_empty());
    assert!(matches!(
        app.user_settings.account.danger,
        Some(DangerModal::Delete {
            submitting: false,
            ..
        })
    ));
    let effects = account(&mut app, AccountAction::ConfirmDelete);
    let (id, req) = only_request(&effects);
    assert!(matches!(req, ApiRequest::DeleteAccount { sudo: None }));
    // The identity check comes after the last confirm.
    refused(&mut app, id, sudo_required());
    assert!(app.admin.sudo.prompt.is_some());
    let effects = verify(&mut app, password("EXAMPLE-PASSWORD"));
    assert!(matches!(
        only_request(&effects).1,
        ApiRequest::DeleteAccount { sudo: Some(_) }
    ));
    let effects = answer(&mut app, ApiResult::AccountDeleted(Default::default()));
    assert!(matches!(app.session.auth, Auth::LoggedOut { error: None }));
    assert!(
        effects
            .iter()
            .any(|effect| matches!(effect, Effect::Persist(PersistOp::ClearToken)))
    );
}

#[test]
fn every_secret_type_debugs_as_its_name() {
    let mut app = app();
    // Every secret of the machines live at once.
    account(&mut app, AccountAction::OpenPassword);
    let (id, _) = only_request(&submit_password(&mut app, NEW_PASSWORD, NEW_PASSWORD));
    refused(&mut app, id, sudo_required());
    let kit: RecoveryKit = serde_json::from_str(KIT_CREATED).expect("kit fixture");
    answer(&mut app, ApiResult::RecoveryKitCreated(kit));
    security(&mut app, SecurityAction::OpenTotpSetup);
    answer(
        &mut app,
        ApiResult::TotpSecretPrepared {
            otpauth: SecretString::from(OTPAUTH),
        },
    );
    answer(&mut app, ApiResult::BackupCodes(backup_codes()));
    open_tab(&mut app, SettingsTab::Devices);
    answer(&mut app, ApiResult::Sessions(sessions()));
    security(&mut app, SecurityAction::SignOutAllOthers);
    open_tab(&mut app, SettingsTab::AccountSecurity);
    answer(&mut app, ApiResult::Passkeys(passkeys()));
    security(
        &mut app,
        SecurityAction::RenamePasskey(Private("EXAMPLE-CREDENTIAL-ID-1".to_owned())),
    );
    open_tab(&mut app, SettingsTab::AuthorizedApps);
    answer(&mut app, ApiResult::Authorizations(authorizations()));

    let actions = [
        format!(
            "{:?}",
            AccountAction::SubmitPassword {
                new_password: Typed::new(NEW_PASSWORD),
                confirm: Typed::new(NEW_PASSWORD),
            }
        ),
        format!(
            "{:?}",
            SecurityAction::SubmitTotpCode(Typed::new("EXAMPLE-CODE"))
        ),
        format!(
            "{:?}",
            SecurityAction::SubmitPasskeyName(Private("EXAMPLE-NAME".to_owned()))
        ),
        format!(
            "{:?}",
            SecurityAction::ToggleSession(Private("EXAMPLE-SESSION-HASH-2".to_owned()))
        ),
    ];
    let text = format!("{} {}", state_text(&app), actions.join(" "));
    for secret in [
        NEW_PASSWORD,
        "EXAMPLE-RECOVERY-KEY",
        "EXAMPLETOTPSECRET",
        "otpauth",
        "test-000",
        "EXAMPLE-CODE",
        "EXAMPLE-NAME",
        "EXAMPLE-SESSION-HASH",
        "198.51.100",
        "Exampleville",
        "EXAMPLE-CREDENTIAL-ID",
        "Example security key",
        "Example App",
    ] {
        assert!(!text.contains(secret), "{secret} in {text}");
    }
}

#[test]
fn cancelled_sudo_fails_quietly_and_keeps_the_modal() {
    let mut app = app();
    account(&mut app, AccountAction::OpenPassword);
    let (id, _) = only_request(&submit_password(&mut app, NEW_PASSWORD, NEW_PASSWORD));
    refused(&mut app, id, sudo_required());
    app.apply(CoreEvent::User(UserAction::Admin(AdminAction::Sudo(
        SudoAction::Cancel,
    ))));
    let modal = app.user_settings.account.password.as_ref().expect("kept");
    assert!(!modal.submitting && modal.error.is_none());
    assert_eq!(app.admin.toast, None);
    // It can be sent again.
    assert_eq!(
        requests(&submit_password(&mut app, NEW_PASSWORD, NEW_PASSWORD)).len(),
        1
    );

    security(&mut app, SecurityAction::OpenTotpSetup);
    answer(
        &mut app,
        ApiResult::TotpSecretPrepared {
            otpauth: SecretString::from(OTPAUTH),
        },
    );
    let (id, _) = only_request(&security(
        &mut app,
        SecurityAction::SubmitTotpCode(Typed::new("123456")),
    ));
    refused(&mut app, id, sudo_required());
    let effects = app.apply(CoreEvent::User(UserAction::Admin(AdminAction::Sudo(
        SudoAction::Cancel,
    ))));
    assert!(
        commands(&effects).is_empty(),
        "the secret is kept for a retry"
    );
    let Some(TotpModal::Setup(setup)) = &app.user_settings.security.totp else {
        panic!("kept");
    };
    assert!(!setup.form.submitting && setup.form.error.is_none());
    assert!(setup.otpauth().is_some());

    // A refusal of the danger zone's request after the identity check shows its text.
    account(&mut app, AccountAction::OpenDisable);
    let (id, _) = only_request(&account(&mut app, AccountAction::ConfirmDisable));
    refused(&mut app, id, sudo_required());
    app.apply(CoreEvent::User(UserAction::Admin(AdminAction::Sudo(
        SudoAction::Cancel,
    ))));
    assert_eq!(
        app.user_settings.account.danger,
        Some(DangerModal::Disable {
            submitting: false,
            error: None
        })
    );
}

/// The kit modal says whether the new kit replaced an older one, as the original's
/// `createAndShowRecoveryKit` (`RecoveryKitCommands.ts:70-80`): `replaced` when the account
/// had a kit, or when its status is unknown (`currentUserHasRecoveryKit` answers `true` when
/// it cannot ask), else `created`.
#[test]
fn kit_modal_says_whether_it_replaced_an_older_kit() {
    let created = |app: &mut App| {
        let kit: RecoveryKit = serde_json::from_str(KIT_CREATED).expect("kit fixture");
        answer(app, ApiResult::RecoveryKitCreated(kit));
        app.user_settings
            .account
            .kit_modal
            .as_ref()
            .expect("shown")
            .replaced
    };

    // No kit yet: the alert's button, then the row's.
    let mut app = app();
    answer(&mut app, ApiResult::RecoveryKitStatus(kit_status(false)));
    account(&mut app, AccountAction::CreateKitFromReminder);
    assert!(!created(&mut app), "the first kit is created, not replaced");
    let mut app = self::app();
    answer(&mut app, ApiResult::RecoveryKitStatus(kit_status(false)));
    account(&mut app, AccountAction::CreateKit);
    assert!(!created(&mut app));

    // A kit: "Create a new kit", confirmed.
    let mut app = self::app();
    answer(&mut app, ApiResult::RecoveryKitStatus(kit_status(true)));
    account(&mut app, AccountAction::CreateKit);
    account(&mut app, AccountAction::ConfirmNewKit);
    assert!(created(&mut app), "the old kit no longer works");

    // The status was never answered: replaced, as the original's fallback.
    let mut app = self::app();
    account(&mut app, AccountAction::CreateKit);
    account(&mut app, AccountAction::ConfirmNewKit);
    assert!(created(&mut app));

    // The kit just created replaces the next one.
    account(&mut app, AccountAction::SetKitSaved(true));
    account(&mut app, AccountAction::CloseKit);
    account(&mut app, AccountAction::CreateKit);
    account(&mut app, AccountAction::ConfirmNewKit);
    assert!(created(&mut app));
}

fn with_authenticators(app: &mut App, types: Vec<AuthenticatorType>) {
    let mut user = app.session.user().expect("logged in").clone();
    user.mfa_enabled = !types.is_empty();
    user.authenticator_types = types;
    app.apply(CoreEvent::Gateway(GatewayEvent::UserUpdate(Box::new(user))));
}

/// A passkey second factor counts as one, as the original's `hasPasskeyMfa` and `hasAnyMfa`
/// (`SecurityTab.tsx:153-155`): the backup codes row is offered with it
/// (`SecurityTab.tsx:376`), and the last passkey's delete warns (`isLastPasskeyWithMfa`,
/// `SecurityTab.tsx:236`).
#[test]
fn passkey_second_factor_counts_as_one() {
    let mut app = app();
    let page = security_page(&app).expect("page");
    assert!(!page.totp_on && !page.passkey_mfa && !page.any_mfa);
    assert!(!page.last_passkey_mfa);

    with_authenticators(&mut app, vec![AuthenticatorType::WebAuthn]);
    let page = security_page(&app).expect("page");
    assert!(!page.totp_on, "no authenticator app");
    assert!(page.passkey_mfa && page.any_mfa);
    // The list not fetched yet, then two passkeys: not the last.
    assert!(!page.last_passkey_mfa);
    answer(&mut app, ApiResult::Passkeys(passkeys()));
    assert!(!security_page(&app).expect("page").last_passkey_mfa);
    let mut one = passkeys();
    one.truncate(1);
    answer(&mut app, ApiResult::Passkeys(one.clone()));
    assert!(security_page(&app).expect("page").last_passkey_mfa);

    // Both factors.
    with_authenticators(
        &mut app,
        vec![AuthenticatorType::Totp, AuthenticatorType::WebAuthn],
    );
    let page = security_page(&app).expect("page");
    assert!(page.totp_on && page.passkey_mfa && page.any_mfa && page.last_passkey_mfa);

    // The authenticator app alone: one passkey left, but passkeys are no second factor.
    with_totp(&mut app);
    let page = security_page(&app).expect("page");
    assert!(page.totp_on && !page.passkey_mfa && page.any_mfa);
    assert!(!page.last_passkey_mfa);
}

/// Each event that puts up an admin toast counts one, the same text again included; an
/// event that puts up none keeps the last; logging out forgets it (#1551).
#[test]
fn admin_toasts_are_counted_and_kept_until_the_next() {
    let mut app = app();
    let start = app.admin.toasts;
    assert_eq!(app.admin.toast, None);

    answer(&mut app, ApiResult::PasswordChanged);
    assert_eq!(app.admin.toast.as_deref(), Some(PASSWORD_CHANGED));
    assert_eq!(app.admin.toasts, start + 1);

    // An event that puts up nothing keeps the toast and the count.
    account(&mut app, AccountAction::OpenPassword);
    assert_eq!(app.admin.toast.as_deref(), Some(PASSWORD_CHANGED));
    assert_eq!(app.admin.toasts, start + 1);

    // The same toast again counts again.
    answer(&mut app, ApiResult::PasswordChanged);
    assert_eq!(app.admin.toasts, start + 2);

    app.apply(CoreEvent::User(UserAction::Logout));
    assert_eq!(app.admin.toast, None);
}
