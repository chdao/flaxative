//! The security machines (Settings spec §8.4, §8.5, §8.7; Settings plan Task 13): devices,
//! two-factor authentication, backup codes, passkeys and authorized apps.
//!
//! The lists are fetched when their page opens and after a change (sign-out); they live in
//! memory only. The sudo-capable requests go through [`admin::sudo`](crate::admin::sudo)
//! as the account's; a cancelled identity check fails quietly and leaves the modal open.
//!
//! Secrets: the authenticator secret never reaches the store (the runtime keeps it, Settings
//! spec §8.5); the `otpauth://` text it answers with lives in [`TotpSetup`] only while the
//! set-up modal is open, and closing it asks the runtime to forget the secret. The backup
//! codes live in [`BackupCodesModal`] until it closes. Turning two-factor on or off drops the
//! runtime's sudo token. Every type holding one of them, a session hash, a passkey id or name,
//! has a `Debug` that is its name only.

use std::fmt;

use flaxative_i18n::{msg, t};
use fluxer_proto::Snowflake;
use fluxer_proto::errors::validation::{INVALID_CODE, INVALID_MFA_CODE};
use fluxer_proto::models::{
    AuthSession, AuthenticatorType, BackupCodes, LOGOUT_SESSIONS_MAX, OAuth2Authorization,
    PASSKEY_NAME_MAX, Passkey, REVOKE_AUTHORIZATIONS_MAX,
};
use secrecy::{ExposeSecret, SecretString};

use super::account::{AccountCtx, Typed, error_text, has_code, opened_tab};
use super::{Private, SettingsCommand};
use crate::admin::Admin;
use crate::admin::sudo::{self, AccountOutcome, ENTER_THE_CODE, SudoOutcome};
use crate::effect::{ApiRequest, Effect, Effects};
use crate::event::{ApiResult, CoreEvent, SettingsTab, UserAction};
use crate::ids::EffectId;
use crate::selectors::profile::{PRODUCT_NAME, user_tag};

/// The enable toast (`auth/components/modals/MfaTotpEnableModal.tsx:41`).
pub const TOTP_ENABLED: &str = msg!("Two-factor authentication enabled");
/// The disable toast (`auth/components/modals/MfaTotpDisableModal.tsx:31`).
pub const TOTP_DISABLED: &str = msg!("Two-factor authentication disabled");
/// A wrong code whose refusal has no text of its own: the server's text for `INVALID_CODE`
/// (`packages/errors/src/i18n/ErrorI18nMessages.ts:194`).
pub const INVALID_CODE_TEXT: &str = msg!("Invalid code.");
/// The regenerate toast (`auth/components/modals/BackupCodesRegenerateModal.tsx:20`).
pub const BACKUP_CODES_REGENERATED: &str = msg!("Backup codes regenerated");
/// The backup codes failed to load (`auth/components/modals/BackupCodesViewModal.tsx:38`).
pub const BACKUP_CODES_UNAVAILABLE: &str = msg!("Unable to load backup codes");
/// A passkey failed to delete (`account_security_tab/SecurityTab.tsx:53`).
pub const PASSKEY_DELETE_FAILED: &str = msg!("Couldn't delete passkey");
/// The server's text for a name of the wrong length, with the passkey limits
/// (`ErrorI18nMessages.ts:536`, `limits.string_length_invalid`).
pub const PASSKEY_NAME_LENGTH: &str = msg!("String length must be between 1 and 100 characters.");
/// Under the passkey list: adding one is not built (new string, Settings spec §8.5).
pub const ADD_PASSKEYS_IN_WEB_APP: &str = msg!("Add passkeys in the web app.");
/// The sign-out toast (`auth/components/modals/DeviceRevokeModal.tsx:20`).
pub const DEVICE_REVOKED: &str = msg!("Device revoked");
/// The revoke toast (`tabs/AuthorizedAppsTab.tsx:68`).
pub const APPLICATION_ACCESS_REVOKED: &str = msg!("Application access revoked");

/// A list fetched when its page opens: in memory only.
#[derive(Clone, Debug)]
pub struct Fetched<T> {
    /// The last answer.
    pub value: Option<T>,
    /// The last fetch failed (the page shows its error slate with "Try again").
    pub failed: bool,
    in_flight: Option<EffectId>,
}

impl<T> Default for Fetched<T> {
    fn default() -> Self {
        Self {
            value: None,
            failed: false,
            in_flight: None,
        }
    }
}

impl<T> Fetched<T> {
    /// A fetch is on its way.
    #[must_use]
    pub fn loading(&self) -> bool {
        self.in_flight.is_some()
    }

    fn fetch(&mut self, effects: &mut Effects<'_>, req: ApiRequest) {
        if self.in_flight.is_none() {
            self.failed = false;
            self.in_flight = Some(effects.api(req));
        }
    }

    fn answer(&mut self, value: T) {
        self.in_flight = None;
        self.failed = false;
        self.value = Some(value);
    }

    fn failed(&mut self, id: EffectId) -> bool {
        if self.in_flight == Some(id) {
            self.in_flight = None;
            self.failed = true;
            true
        } else {
            false
        }
    }
}

/// The security machines' state, in
/// [`UserSettingsState::security`](super::UserSettingsState::security). Dropped with the
/// account.
#[derive(Clone, Debug, Default)]
pub struct SecurityState {
    /// `GET /auth/sessions`, fetched when Devices opens and after a sign-out.
    pub sessions: Fetched<Vec<AuthSession>>,
    /// The other devices ticked, by hash.
    pub selected_sessions: Vec<Private<String>>,
    /// The sign-out confirm, with the hashes it signs out.
    pub sign_out: Option<SignOutConfirm>,
    /// "Set up" or "Turn off" for the authenticator app.
    pub totp: Option<TotpModal>,
    /// The backup codes, shown.
    pub backup_codes: Option<BackupCodesModal>,
    /// A backup-code request is on its way (`Some(true)`: a regeneration).
    pub backup_codes_pending: Option<bool>,
    /// `GET …/webauthn/credentials`, fetched when Account opens and after a change.
    pub passkeys: Fetched<Vec<Passkey>>,
    /// "Rename" is open.
    pub passkey_rename: Option<PasskeyRename>,
    /// "Delete passkey" is asking.
    pub passkey_delete: Option<PasskeyDelete>,
    /// `GET /oauth2/@me/authorizations`, fetched when Authorized apps opens.
    pub authorizations: Fetched<Vec<OAuth2Authorization>>,
    /// The applications ticked.
    pub selected_apps: Vec<Snowflake>,
    /// The revoke confirm, with the applications it revokes.
    pub revoke: Option<RevokeConfirm>,
    revoke_request: Option<EffectId>,
}

/// "Sign out N devices" / "Sign out all other devices", asking (`DeviceRevokeModal.tsx`).
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct SignOutConfirm {
    pub hashes: Private<Vec<String>>,
    pub submitting: bool,
}

/// The authenticator app's modals.
#[derive(Clone, Debug)]
pub enum TotpModal {
    /// `MfaTotpEnableModal.tsx`.
    Setup(TotpSetup),
    /// `MfaTotpDisableModal.tsx`.
    Disable(TotpCodeForm),
}

/// The set-up modal: the `otpauth://` text the runtime answered with (for the QR code and
/// the setup key), and the code form.
#[derive(Clone, Default)]
pub struct TotpSetup {
    otpauth: Option<SecretString>,
    pub form: TotpCodeForm,
}

impl TotpSetup {
    /// The `otpauth://totp/…` text, once the runtime has prepared the secret.
    #[must_use]
    pub fn otpauth(&self) -> Option<&SecretString> {
        self.otpauth.as_ref()
    }
}

impl fmt::Debug for TotpSetup {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str("TotpSetup")
    }
}

/// The code field's state (its text stays in the view).
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct TotpCodeForm {
    pub error: Option<String>,
    pub submitting: bool,
}

/// The backup codes shown once (`BackupCodesModal`), with "Regenerate" and its confirm.
#[derive(Clone)]
pub struct BackupCodesModal {
    codes: BackupCodes,
    /// "Regenerate backup codes" is asking.
    pub regenerate_confirm: bool,
}

impl BackupCodesModal {
    /// The codes, for the view and for "Copy".
    #[must_use]
    pub fn codes(&self) -> &BackupCodes {
        &self.codes
    }
}

impl fmt::Debug for BackupCodesModal {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str("BackupCodesModal")
    }
}

/// "Rename" of a passkey (`PasskeyNameModal.tsx`).
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct PasskeyRename {
    pub id: Private<String>,
    pub error: Option<String>,
    /// The name on its way, while submitting.
    pending: Option<Private<String>>,
}

impl PasskeyRename {
    /// The request is on its way.
    #[must_use]
    pub fn submitting(&self) -> bool {
        self.pending.is_some()
    }
}

/// "Delete passkey", asking.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct PasskeyDelete {
    pub id: Private<String>,
    pub submitting: bool,
}

/// "Revoke N apps", asking (`AuthorizedAppsTab.tsx`).
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct RevokeConfirm {
    pub application_ids: Vec<Snowflake>,
    pub submitting: bool,
}

/// Something done on the Security section, Devices or Authorized apps, carried by
/// [`SettingsAction::Security`](super::SettingsAction::Security). Append-only.
#[derive(Clone, Debug, PartialEq)]
pub enum SecurityAction {
    /// "Try again" on the Devices page.
    RefreshSessions,
    /// Tick or untick another device.
    ToggleSession(Private<String>),
    /// "Revoke" on one other device.
    SignOutSession(Private<String>),
    /// "Sign out N devices".
    SignOutSelected,
    /// "Sign out all other devices".
    SignOutAllOthers,
    /// "Continue" in the sign-out confirm.
    ConfirmSignOut,
    /// "Cancel" in the sign-out confirm.
    CancelSignOut,
    /// "Set up" (authenticator app).
    OpenTotpSetup,
    /// "Turn off" (authenticator app).
    OpenTotpDisable,
    /// The code (set-up: from the app; turning off: from the app or a backup code).
    SubmitTotpCode(Typed),
    /// Close either authenticator modal.
    CloseTotp,
    /// "View codes".
    ViewBackupCodes,
    /// "Regenerate" in the codes modal: asks first.
    RegenerateBackupCodes,
    /// "Continue" in the regenerate confirm.
    ConfirmRegenerateBackupCodes,
    /// "Cancel" in the regenerate confirm.
    CancelRegenerateBackupCodes,
    /// Close the codes modal: the codes are dropped.
    CloseBackupCodes,
    /// "Try again" on the passkey list.
    RefreshPasskeys,
    /// "Rename" on a passkey.
    RenamePasskey(Private<String>),
    /// "Save" in the rename modal, with the name typed.
    SubmitPasskeyName(Private<String>),
    /// "Cancel" in the rename modal.
    CancelRenamePasskey,
    /// "Delete" on a passkey: asks first.
    DeletePasskey(Private<String>),
    /// "Delete passkey" in the confirm.
    ConfirmDeletePasskey,
    /// "Cancel" in the confirm.
    CancelDeletePasskey,
    /// "Try again" on the Authorized apps page.
    RefreshAuthorizations,
    /// Tick or untick an application.
    ToggleApp(Snowflake),
    /// "Revoke access" on one application: asks first.
    RevokeApp(Snowflake),
    /// "Revoke N apps" for the ticked ones.
    RevokeSelectedApps,
    /// "Revoke all apps".
    RevokeAllApps,
    /// "Continue" in the revoke confirm.
    ConfirmRevoke,
    /// "Cancel" in the revoke confirm.
    CancelRevoke,
}

pub(crate) fn reduce(
    state: &mut SecurityState,
    outcomes: &[AccountOutcome],
    event: &CoreEvent,
    ctx: &AccountCtx<'_>,
    admin: &mut Admin,
    effects: &mut Effects<'_>,
) {
    match opened_tab(event, ctx.last_settings_tab) {
        Some(SettingsTab::Devices) => state.sessions.fetch(effects, ApiRequest::FetchSessions),
        Some(SettingsTab::AccountSecurity) => {
            state.passkeys.fetch(effects, ApiRequest::FetchPasskeys);
        }
        Some(SettingsTab::AuthorizedApps) => state
            .authorizations
            .fetch(effects, ApiRequest::FetchAuthorizations),
        _ => {}
    }
    match event {
        CoreEvent::User(UserAction::Settings(super::SettingsAction::Security(action))) => {
            on_action(state, action, ctx, admin, effects);
        }
        CoreEvent::Api(result) => on_answer(state, result, admin, effects),
        CoreEvent::EffectFailed { id, error } => {
            if state.revoke_request == Some(*id) {
                state.revoke_request = None;
                state.revoke = None;
                admin.toast = Some(error_text(error, &error.to_string()));
            }
            let _ = state.sessions.failed(*id)
                || state.passkeys.failed(*id)
                || state.authorizations.failed(*id);
        }
        _ => {}
    }
    for AccountOutcome { request, outcome } in outcomes {
        on_outcome(state, request, outcome, admin);
    }
}

/// The hashes of the sessions that are not this one.
fn other_hashes(state: &SecurityState) -> Vec<String> {
    state
        .sessions
        .value
        .iter()
        .flatten()
        .filter(|session| !session.current)
        .map(|session| session.id_hash.clone())
        .collect()
}

#[expect(
    clippy::too_many_lines,
    reason = "one arm per action of three pages, each a few lines"
)]
fn on_action(
    state: &mut SecurityState,
    action: &SecurityAction,
    ctx: &AccountCtx<'_>,
    admin: &mut Admin,
    effects: &mut Effects<'_>,
) {
    match action {
        SecurityAction::RefreshSessions => {
            state.sessions.fetch(effects, ApiRequest::FetchSessions);
        }
        SecurityAction::ToggleSession(hash) => {
            if !other_hashes(state).contains(&hash.0) {
                return;
            }
            if let Some(at) = state.selected_sessions.iter().position(|h| h == hash) {
                state.selected_sessions.remove(at);
            } else {
                state.selected_sessions.push(hash.clone());
            }
        }
        SecurityAction::SignOutSession(hash) => {
            if other_hashes(state).contains(&hash.0) {
                ask_sign_out(state, vec![hash.0.clone()]);
            }
        }
        SecurityAction::SignOutSelected => {
            let hashes = state
                .selected_sessions
                .iter()
                .map(|hash| hash.0.clone())
                .collect();
            ask_sign_out(state, hashes);
        }
        // There is no "every other session" route: every hash but the current one
        // (`DevicesTab.tsx:363-374`).
        SecurityAction::SignOutAllOthers => ask_sign_out(state, other_hashes(state)),
        SecurityAction::ConfirmSignOut => {
            if let Some(confirm) = state.sign_out.as_mut()
                && !confirm.submitting
            {
                confirm.submitting = true;
                let mut hashes = confirm.hashes.0.clone();
                hashes.truncate(LOGOUT_SESSIONS_MAX);
                sudo::send(
                    &mut admin.sudo,
                    effects,
                    ApiRequest::LogoutSessions {
                        session_id_hashes: Private(hashes),
                        sudo: None,
                    },
                );
            }
        }
        SecurityAction::CancelSignOut => state.sign_out = None,
        SecurityAction::OpenTotpSetup => {
            if state.totp.is_some() || totp_on(ctx) {
                return;
            }
            let Some(me) = ctx.session.user() else {
                return;
            };
            state.totp = Some(TotpModal::Setup(TotpSetup::default()));
            // `encodeTotpSecretAsURL(user.email ?? user.tag, secret)`, issuer the product name.
            let account = me
                .email
                .clone()
                .unwrap_or_else(|| user_tag(&me.partial(), ctx.session.unique_usernames));
            effects.push(Effect::Settings(SettingsCommand::PrepareTotpSecret {
                issuer: PRODUCT_NAME.to_owned(),
                account: Private(account),
            }));
        }
        SecurityAction::OpenTotpDisable => {
            if state.totp.is_none() && totp_on(ctx) {
                state.totp = Some(TotpModal::Disable(TotpCodeForm::default()));
            }
        }
        SecurityAction::SubmitTotpCode(code) => submit_code(state, code, admin, effects),
        SecurityAction::CloseTotp => close_totp(state, effects),
        SecurityAction::ViewBackupCodes => {
            if state.backup_codes_pending.is_none() {
                state.backup_codes_pending = Some(false);
                sudo::send(
                    &mut admin.sudo,
                    effects,
                    ApiRequest::FetchBackupCodes {
                        regenerate: false,
                        sudo: None,
                    },
                );
            }
        }
        SecurityAction::RegenerateBackupCodes => {
            if let Some(modal) = state.backup_codes.as_mut() {
                modal.regenerate_confirm = true;
            }
        }
        SecurityAction::ConfirmRegenerateBackupCodes => {
            if state
                .backup_codes
                .as_ref()
                .is_some_and(|modal| modal.regenerate_confirm)
                && state.backup_codes_pending.is_none()
            {
                state.backup_codes_pending = Some(true);
                sudo::send(
                    &mut admin.sudo,
                    effects,
                    ApiRequest::FetchBackupCodes {
                        regenerate: true,
                        sudo: None,
                    },
                );
            }
        }
        SecurityAction::CancelRegenerateBackupCodes => {
            if let Some(modal) = state.backup_codes.as_mut() {
                modal.regenerate_confirm = false;
            }
        }
        SecurityAction::CloseBackupCodes => state.backup_codes = None,
        SecurityAction::RefreshPasskeys => {
            state.passkeys.fetch(effects, ApiRequest::FetchPasskeys);
        }
        SecurityAction::RenamePasskey(id) => {
            if has_passkey(state, id) {
                state.passkey_rename = Some(PasskeyRename {
                    id: id.clone(),
                    error: None,
                    pending: None,
                });
            }
        }
        SecurityAction::SubmitPasskeyName(name) => {
            let Some(rename) = state.passkey_rename.as_mut() else {
                return;
            };
            if rename.pending.is_some() {
                return;
            }
            // `data.name.trim()`; 1 to 100 characters (the server's limit).
            let name = name.0.trim();
            if !(1..=PASSKEY_NAME_MAX).contains(&name.chars().count()) {
                rename.error = Some(t(PASSKEY_NAME_LENGTH).to_owned());
                return;
            }
            rename.error = None;
            rename.pending = Some(Private(name.to_owned()));
            sudo::send(
                &mut admin.sudo,
                effects,
                ApiRequest::RenamePasskey {
                    id: rename.id.clone(),
                    name: Private(name.to_owned()),
                    sudo: None,
                },
            );
        }
        SecurityAction::CancelRenamePasskey => state.passkey_rename = None,
        SecurityAction::DeletePasskey(id) => {
            if has_passkey(state, id) {
                state.passkey_delete = Some(PasskeyDelete {
                    id: id.clone(),
                    submitting: false,
                });
            }
        }
        SecurityAction::ConfirmDeletePasskey => {
            if let Some(delete) = state.passkey_delete.as_mut()
                && !delete.submitting
            {
                delete.submitting = true;
                sudo::send(
                    &mut admin.sudo,
                    effects,
                    ApiRequest::DeletePasskey {
                        id: delete.id.clone(),
                        sudo: None,
                    },
                );
            }
        }
        SecurityAction::CancelDeletePasskey => state.passkey_delete = None,
        SecurityAction::RefreshAuthorizations => state
            .authorizations
            .fetch(effects, ApiRequest::FetchAuthorizations),
        SecurityAction::ToggleApp(id) => {
            if !app_ids(state).contains(id) {
                return;
            }
            if let Some(at) = state.selected_apps.iter().position(|app| app == id) {
                state.selected_apps.remove(at);
            } else {
                state.selected_apps.push(*id);
            }
        }
        SecurityAction::RevokeApp(id) => {
            if app_ids(state).contains(id) {
                ask_revoke(state, vec![*id]);
            }
        }
        SecurityAction::RevokeSelectedApps => ask_revoke(state, state.selected_apps.clone()),
        SecurityAction::RevokeAllApps => ask_revoke(state, app_ids(state)),
        SecurityAction::ConfirmRevoke => {
            if let Some(confirm) = state.revoke.as_mut()
                && !confirm.submitting
            {
                confirm.submitting = true;
                let mut application_ids = confirm.application_ids.clone();
                application_ids.truncate(REVOKE_AUTHORIZATIONS_MAX);
                state.revoke_request =
                    Some(effects.api(ApiRequest::RevokeAuthorizations { application_ids }));
            }
        }
        SecurityAction::CancelRevoke => {
            if state
                .revoke
                .as_ref()
                .is_some_and(|confirm| !confirm.submitting)
            {
                state.revoke = None;
            }
        }
    }
}

/// Whether the account has an authenticator app (`authenticatorTypes` includes TOTP).
pub(crate) fn totp_on(ctx: &AccountCtx<'_>) -> bool {
    ctx.session.user().is_some_and(|user| {
        user.authenticator_types.contains(&AuthenticatorType::Totp)
            || (user.authenticator_types.is_empty() && user.mfa_enabled)
    })
}

/// Whether passkeys are a second factor of the account (`authenticatorTypes` includes
/// WebAuthn, `SecurityTab.tsx:154`).
pub(crate) fn passkey_mfa(ctx: &AccountCtx<'_>) -> bool {
    ctx.session.user().is_some_and(|user| {
        user.authenticator_types
            .contains(&AuthenticatorType::WebAuthn)
    })
}

fn has_passkey(state: &SecurityState, id: &Private<String>) -> bool {
    state
        .passkeys
        .value
        .iter()
        .flatten()
        .any(|passkey| passkey.id == id.0)
}

fn app_ids(state: &SecurityState) -> Vec<Snowflake> {
    state
        .authorizations
        .value
        .iter()
        .flatten()
        .map(|authorization| authorization.application.id)
        .collect()
}

fn ask_sign_out(state: &mut SecurityState, hashes: Vec<String>) {
    if !hashes.is_empty() && state.sign_out.is_none() {
        state.sign_out = Some(SignOutConfirm {
            hashes: Private(hashes),
            submitting: false,
        });
    }
}

fn ask_revoke(state: &mut SecurityState, application_ids: Vec<Snowflake>) {
    if !application_ids.is_empty() && state.revoke.is_none() {
        state.revoke = Some(RevokeConfirm {
            application_ids,
            submitting: false,
        });
    }
}

fn submit_code(
    state: &mut SecurityState,
    code: &Typed,
    admin: &mut Admin,
    effects: &mut Effects<'_>,
) {
    // `data.code.split(' ').join('')`.
    let code: String = code
        .0
        .expose_secret()
        .chars()
        .filter(|c| *c != ' ')
        .collect();
    let (form, request) = match state.totp.as_mut() {
        Some(TotpModal::Setup(setup)) => {
            if setup.otpauth.is_none() {
                return;
            }
            let request = ApiRequest::EnableTotp {
                code: SecretString::from(code.clone()),
                sudo: None,
            };
            (&mut setup.form, request)
        }
        Some(TotpModal::Disable(form)) => {
            let request = ApiRequest::DisableTotp {
                code: SecretString::from(code.clone()),
                sudo: None,
            };
            (form, request)
        }
        None => return,
    };
    if form.submitting {
        return;
    }
    if code.is_empty() {
        form.error = Some(ENTER_THE_CODE.to_owned());
        return;
    }
    form.error = None;
    form.submitting = true;
    sudo::send(&mut admin.sudo, effects, request);
}

fn close_totp(state: &mut SecurityState, effects: &mut Effects<'_>) {
    if let Some(TotpModal::Setup(_)) = state.totp.take() {
        effects.push(Effect::Settings(SettingsCommand::ForgetTotpSecret));
    }
}

fn on_answer(
    state: &mut SecurityState,
    result: &ApiResult,
    admin: &mut Admin,
    effects: &mut Effects<'_>,
) {
    match result {
        ApiResult::Sessions(sessions) => {
            state.sessions.answer(sessions.clone());
            let others = other_hashes(state);
            state
                .selected_sessions
                .retain(|hash| others.contains(&hash.0));
        }
        ApiResult::SessionsLoggedOut => {
            state.sign_out = None;
            state.selected_sessions.clear();
            admin.toast = Some(t(DEVICE_REVOKED).to_owned());
            state.sessions.fetch(effects, ApiRequest::FetchSessions);
        }
        ApiResult::TotpSecretPrepared { otpauth } => match state.totp.as_mut() {
            Some(TotpModal::Setup(setup)) => setup.otpauth = Some(otpauth.clone()),
            // The modal closed meanwhile: the runtime forgets the secret again.
            _ => effects.push(Effect::Settings(SettingsCommand::ForgetTotpSecret)),
        },
        ApiResult::TotpEnabled(codes) => {
            close_totp(state, effects);
            effects.push(Effect::Settings(SettingsCommand::DropSudoToken));
            admin.toast = Some(t(TOTP_ENABLED).to_owned());
            state.backup_codes = Some(BackupCodesModal {
                codes: codes.clone(),
                regenerate_confirm: false,
            });
        }
        ApiResult::TotpDisabled => {
            close_totp(state, effects);
            effects.push(Effect::Settings(SettingsCommand::DropSudoToken));
            admin.toast = Some(t(TOTP_DISABLED).to_owned());
        }
        ApiResult::BackupCodes(codes) => {
            if state.backup_codes_pending.take() == Some(true) {
                admin.toast = Some(t(BACKUP_CODES_REGENERATED).to_owned());
            }
            state.backup_codes = Some(BackupCodesModal {
                codes: codes.clone(),
                regenerate_confirm: false,
            });
        }
        ApiResult::Passkeys(passkeys) => state.passkeys.answer(passkeys.clone()),
        ApiResult::PasskeyRenamed { id } => {
            if let Some(rename) = state.passkey_rename.take_if(|rename| rename.id == *id)
                && let Some(Private(name)) = rename.pending
                && let Some(passkey) = state
                    .passkeys
                    .value
                    .iter_mut()
                    .flatten()
                    .find(|passkey| passkey.id == id.0)
            {
                passkey.name = name;
            }
        }
        ApiResult::PasskeyDeleted { id } => {
            state.passkey_delete.take_if(|delete| delete.id == *id);
            if let Some(passkeys) = state.passkeys.value.as_mut() {
                passkeys.retain(|passkey| passkey.id != id.0);
            }
        }
        ApiResult::Authorizations(authorizations) => {
            state.authorizations.answer(authorizations.clone());
            let ids = app_ids(state);
            state.selected_apps.retain(|id| ids.contains(id));
        }
        ApiResult::AuthorizationsRevoked { application_ids } => {
            state.revoke_request = None;
            state.revoke = None;
            state
                .selected_apps
                .retain(|id| !application_ids.contains(id));
            if let Some(authorizations) = state.authorizations.value.as_mut() {
                authorizations.retain(|authorization| {
                    !application_ids.contains(&authorization.application.id)
                });
            }
            admin.toast = Some(t(APPLICATION_ACCESS_REVOKED).to_owned());
        }
        _ => {}
    }
}

fn on_outcome(
    state: &mut SecurityState,
    request: &ApiRequest,
    outcome: &SudoOutcome,
    admin: &mut Admin,
) {
    let failure = match outcome {
        SudoOutcome::Done => return,
        SudoOutcome::Failed(error) => Some(error),
        SudoOutcome::Abandoned => None,
    };
    match request {
        ApiRequest::LogoutSessions { .. } => match failure {
            Some(error) => {
                state.sign_out = None;
                admin.toast = Some(error_text(error, &error.to_string()));
            }
            None => {
                if let Some(confirm) = state.sign_out.as_mut() {
                    confirm.submitting = false;
                }
            }
        },
        ApiRequest::EnableTotp { .. } | ApiRequest::DisableTotp { .. } => {
            let form = match state.totp.as_mut() {
                Some(TotpModal::Setup(setup)) => &mut setup.form,
                Some(TotpModal::Disable(form)) => form,
                None => return,
            };
            form.submitting = false;
            // A wrong code: the route's own `INVALID_CODE`, or, turning off (whose handler
            // copies `code` into `mfa_code`), the identity check's `INVALID_MFA_CODE`. Either
            // way the modal stays for another try.
            form.error = failure.map(|error| {
                if has_code(error, INVALID_CODE) || has_code(error, INVALID_MFA_CODE) {
                    error_text(error, t(INVALID_CODE_TEXT))
                } else {
                    error_text(error, &error.to_string())
                }
            });
        }
        ApiRequest::FetchBackupCodes { .. } => {
            state.backup_codes_pending = None;
            if let Some(modal) = state.backup_codes.as_mut() {
                modal.regenerate_confirm = false;
            }
            if let Some(error) = failure {
                admin.toast = Some(error_text(error, t(BACKUP_CODES_UNAVAILABLE)));
            }
        }
        ApiRequest::RenamePasskey { id, .. } => {
            if let Some(rename) = state.passkey_rename.as_mut()
                && rename.id == *id
            {
                rename.pending = None;
                rename.error = failure.map(|error| error_text(error, &error.to_string()));
            }
        }
        ApiRequest::DeletePasskey { id, .. } => {
            if let Some(delete) = state.passkey_delete.as_mut()
                && delete.id == *id
            {
                delete.submitting = false;
                if let Some(error) = failure {
                    state.passkey_delete = None;
                    admin.toast = Some(error_text(error, t(PASSKEY_DELETE_FAILED)));
                }
            }
        }
        _ => {}
    }
}

/// The secret of an `otpauth://` text (its `secret` parameter), for the setup key the modal
/// shows and copies; `None` without one.
#[must_use]
pub fn setup_key(otpauth: &str) -> Option<&str> {
    let (_, query) = otpauth.split_once('?')?;
    query
        .split('&')
        .find_map(|pair| pair.strip_prefix("secret="))
        .filter(|secret| !secret.is_empty())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn setup_key_reads_the_secret_parameter() {
        assert_eq!(
            setup_key("otpauth://totp/Fluxer:someone?secret=EXAMPLESECRET&issuer=Fluxer"),
            Some("EXAMPLESECRET")
        );
        assert_eq!(
            setup_key("otpauth://totp/Fluxer:someone?issuer=Fluxer"),
            None
        );
        assert_eq!(setup_key("otpauth://totp/Fluxer:someone"), None);
    }
}
