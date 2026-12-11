//! The account machines (Settings spec §8.1–§8.3, §8.6; Settings plan Task 13): the password
//! change, the recovery kit, disabling and deleting the account.
//!
//! Every request that the identity check guards goes out through
//! [`admin::sudo`](crate::admin::sudo) as the account's ([`SudoOutcome`]s land in
//! [`UserSettingsState::sudo_outcomes`](super::UserSettingsState::sudo_outcomes)); a
//! destructive one only after its last confirmation. A cancelled identity check fails quietly
//! and leaves the modal open.
//!
//! No secret stays longer than its modal: the new password passes from the action into the
//! request (which only the identity check keeps, while it is on its way), and the recovery
//! key lives in [`RecoveryKitModal`] until it closes. Their `Debug` is their name only.
//!
//! The security machines (two-factor authentication, backup codes, passkeys, devices,
//! authorized apps) are [`security`](super::security); [`reduce`] runs both.

use std::fmt;

use flaxative_i18n::{msg, t};
use fluxer_proto::Snowflake;
use fluxer_proto::Timestamp;
use fluxer_proto::models::{PASSWORD_MAX, PASSWORD_MIN, RecoveryKitStatus};
use secrecy::{ExposeSecret, SecretString};

use super::UserSettingsState;
use super::security;
use crate::admin::Admin;
use crate::admin::sudo::{self, AccountOutcome, SudoOutcome};
use crate::effect::{ApiRequest, Effects};
use crate::error::CoreError;
use crate::event::{ApiResult, CoreEvent, SettingsTab, UserAction};
use crate::guilds::Guilds;
use crate::ids::EffectId;
use crate::session::Session;

/// `PASSWORDS_DO_NOT_MATCH_DESCRIPTOR` (`i18n/utils/CommonMessageDescriptors.ts:880`).
pub const PASSWORDS_DO_NOT_MATCH: &str = msg!("The passwords don't match.");
/// The server's own text for `PASSWORD_LENGTH_INVALID` with the route's limits
/// (`packages/errors/src/i18n/ErrorI18nMessages.ts:536`, `limits.string_length_invalid`): the
/// original leaves the length to the browser's field.
pub const PASSWORD_LENGTH: &str = msg!("String length must be between 8 and 256 characters.");
/// The success toast (`user/components/modals/PasswordChangeModal.tsx:152`).
pub const PASSWORD_CHANGED: &str = msg!("Password changed");
/// The password row on an email-identity instance (new string, Settings spec §8.2).
pub const CHANGE_PASSWORD_IN_WEB_APP: &str = msg!("Change your password in the web app.");
/// `RECOVERY_KIT_ERROR_DESCRIPTOR` (`account_security_tab/RecoveryKitSettings.tsx:21`).
pub const RECOVERY_KIT_ERROR: &str = msg!("Could not create a recovery kit");
/// `RECOVERY_KIT_CREATE_FAILED_DESCRIPTOR` (`RecoveryKitCommands.ts`): the kit offered after a
/// sign-up could not be made (#1352).
pub const SIGNUP_KIT_ERROR: &str =
    msg!("Couldn't create your recovery kit. You can create one later in your account settings.");
/// The confirm before a new kit (`RecoveryKitSettings.tsx:26`).
pub const NEW_KIT_TITLE: &str = msg!("Create a new recovery kit?");
/// Its description (`RecoveryKitSettings.tsx:30`).
pub const NEW_KIT_DESCRIPTION: &str =
    msg!("Your current kit stops working as soon as the new one is created.");
/// Its primary button, also the row's button while a kit exists (`RecoveryKitSettings.tsx:34`).
pub const NEW_KIT_CONFIRM: &str = msg!("Create a new kit");

/// What the user typed into a secret field (a password, a code), on its way from the view
/// into one request. Compared as itself; its `Debug` is `Typed(..)`.
#[derive(Clone)]
pub struct Typed(pub SecretString);

impl Typed {
    /// Wraps a field's text.
    #[must_use]
    pub fn new(text: impl Into<String>) -> Self {
        Self(SecretString::from(text.into()))
    }
}

impl PartialEq for Typed {
    fn eq(&self, other: &Self) -> bool {
        self.0.expose_secret() == other.0.expose_secret()
    }
}

impl fmt::Debug for Typed {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str("Typed(..)")
    }
}

/// The account machines' state, in
/// [`UserSettingsState::account`](super::UserSettingsState::account). Dropped with the
/// account.
#[derive(Clone, Debug, Default)]
pub struct AccountState {
    /// "Change password", while open (username instance only).
    pub password: Option<PasswordModal>,
    /// What the server said about the recovery kit; `None` until it was asked.
    pub kit: Option<RecoveryKitStatus>,
    /// "Not now" on the "Save a recovery kit" alert, for this run only (as the original's
    /// `RecoveryKitStatus.dismissReminder`).
    pub kit_reminder_dismissed: bool,
    /// "Create a new recovery kit?" is open.
    pub kit_confirm: bool,
    /// A kit is being created.
    pub kit_creating: bool,
    /// The new kit, shown once.
    pub kit_modal: Option<RecoveryKitModal>,
    /// "Disable account", "Delete account" or the owned-communities warning.
    pub danger: Option<DangerModal>,
    kit_fetch: Option<EffectId>,
    /// The kit being created replaces an older one (read when it was asked for).
    kit_replaces: bool,
    /// The kit being created is the one offered after the sign-up (#1352): its failure says
    /// so.
    kit_offered: bool,
}

/// The password modal (`PasswordChangeModal.tsx`, the username-instance stage). The fields'
/// text stays in the view; it reaches the store only in [`AccountAction::SubmitPassword`].
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct PasswordModal {
    pub error: Option<PasswordError>,
    /// The request is on its way (the identity check may be asking).
    pub submitting: bool,
}

/// Why the password modal refused or failed.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum PasswordError {
    /// Under 8 or over 256 characters.
    Length,
    /// The two fields differ.
    Mismatch,
    /// The server refused, in its words.
    Server(String),
}

impl PasswordError {
    /// The text under the field.
    #[must_use]
    pub fn text(&self) -> &str {
        match self {
            Self::Length => PASSWORD_LENGTH,
            Self::Mismatch => PASSWORDS_DO_NOT_MATCH,
            Self::Server(message) => message,
        }
    }
}

/// Whether "Change password" may be pressed for these two fields (8 to 256 characters,
/// equal), the check [`AccountAction::SubmitPassword`] makes first.
///
/// # Errors
///
/// The first problem, as the modal shows it.
pub fn check_password(new_password: &str, confirm: &str) -> Result<(), PasswordError> {
    let length = new_password.chars().count();
    if !(PASSWORD_MIN..=PASSWORD_MAX).contains(&length) {
        return Err(PasswordError::Length);
    }
    if new_password != confirm {
        return Err(PasswordError::Mismatch);
    }
    Ok(())
}

/// The recovery kit just created: the key exists only here, until the modal closes, which
/// needs the "I saved it" tick (Settings spec §8.3).
#[derive(Clone)]
pub struct RecoveryKitModal {
    key: SecretString,
    pub created_at: Timestamp,
    /// "I saved it".
    pub saved: bool,
    /// The new kit replaced an older one, which no longer works: the modal says so
    /// (`RecoveryKitModal.tsx:51-54`, reason `replaced`). As the original's
    /// `createAndShowRecoveryKit` (`RecoveryKitCommands.ts:70-80`), it is true when the
    /// account had a kit when this one was asked for, or when that was not known yet.
    pub replaced: bool,
}

impl RecoveryKitModal {
    /// The key, for the view to draw in groups and for "Copy".
    #[must_use]
    pub fn key(&self) -> &SecretString {
        &self.key
    }
}

impl fmt::Debug for RecoveryKitModal {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str("RecoveryKitModal")
    }
}

/// The danger zone's modals (`DangerZoneTab.tsx`).
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum DangerModal {
    /// `AccountDisableModal.tsx`.
    Disable {
        submitting: bool,
        error: Option<String>,
    },
    /// `AccountDeleteModal.tsx`.
    Delete {
        submitting: bool,
        error: Option<String>,
    },
    /// `GuildOwnershipWarningModal.tsx`: the account owns these communities, so nothing is
    /// sent.
    OwnsCommunities(Vec<OwnedGuild>),
}

/// A community the user owns, for the warning.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct OwnedGuild {
    pub id: Snowflake,
    pub name: String,
    pub icon: Option<String>,
}

/// Something done on the Account page and its modals, carried by
/// [`SettingsAction::Account`](super::SettingsAction::Account). Append-only.
#[derive(Clone, Debug, PartialEq)]
pub enum AccountAction {
    /// "Change password" (username instance only).
    OpenPassword,
    /// "Cancel", the X, Escape.
    ClosePassword,
    /// "Change password" in the modal, with both fields.
    SubmitPassword { new_password: Typed, confirm: Typed },
    /// The row's button: "Create recovery kit" without a kit, else "Create a new kit" (which
    /// asks first).
    CreateKit,
    /// The alert's "Create recovery kit" (shown only without a kit).
    CreateKitFromReminder,
    /// "Create a new kit" in the confirm.
    ConfirmNewKit,
    /// "Cancel" in the confirm.
    CancelNewKit,
    /// The "I saved it" tick.
    SetKitSaved(bool),
    /// Close the kit modal: only with the tick.
    CloseKit,
    /// "Not now" on the alert.
    DismissKitReminder,
    /// "Disable account".
    OpenDisable,
    /// "Disable account" in the modal.
    ConfirmDisable,
    /// "Delete account": the warning when the user owns communities, else the modal.
    OpenDelete,
    /// "Delete account" in the modal.
    ConfirmDelete,
    /// "Cancel", "Okay", the X: closes any danger modal.
    CloseDanger,
}

/// What the account and security machines read besides their own state.
pub(crate) struct AccountCtx<'a> {
    pub(crate) session: &'a Session,
    pub(crate) guilds: &'a Guilds,
    /// The tab `OpenSettings(None)` opens (the store's UI before this event).
    pub(crate) last_settings_tab: SettingsTab,
}

/// The tab this event opens, if it opens one.
pub(crate) fn opened_tab(event: &CoreEvent, last: SettingsTab) -> Option<SettingsTab> {
    match event {
        CoreEvent::User(UserAction::OpenSettings(tab)) => Some(tab.unwrap_or(last)),
        _ => None,
    }
}

/// The text of a refusal: the server's message, else `fallback`.
pub(crate) fn error_text(error: &CoreError, fallback: &str) -> String {
    match error {
        CoreError::Http { message, .. } if !message.trim().is_empty() => message.clone(),
        _ => fallback.to_owned(),
    }
}

/// Whether the refusal carries `code`.
pub(crate) fn has_code(error: &CoreError, code: &str) -> bool {
    matches!(error, CoreError::Http { code: Some(c), .. } if c == code)
}

/// The account and security machines. Runs after the settings reducer, which took the
/// identity check's account outcomes for this event.
pub(crate) fn reduce(
    state: &mut UserSettingsState,
    event: &CoreEvent,
    ctx: &AccountCtx<'_>,
    admin: &mut Admin,
    effects: &mut Effects<'_>,
) {
    let UserSettingsState {
        account,
        security,
        sudo_outcomes,
        ..
    } = state;
    reduce_account(account, sudo_outcomes, event, ctx, admin, effects);
    security::reduce(security, sudo_outcomes, event, ctx, admin, effects);
}

fn reduce_account(
    state: &mut AccountState,
    outcomes: &[AccountOutcome],
    event: &CoreEvent,
    ctx: &AccountCtx<'_>,
    admin: &mut Admin,
    effects: &mut Effects<'_>,
) {
    let username_sign_in = ctx.session.username_sign_in;
    if opened_tab(event, ctx.last_settings_tab) == Some(SettingsTab::AccountSecurity)
        && username_sign_in
        && state.kit.is_none()
        && state.kit_fetch.is_none()
    {
        state.kit_fetch = Some(effects.api(ApiRequest::FetchRecoveryKitStatus));
    }
    match event {
        CoreEvent::User(UserAction::Settings(super::SettingsAction::Account(action))) => {
            on_action(state, action, ctx, admin, effects);
        }
        CoreEvent::Api(ApiResult::RecoveryKitStatus(status)) => {
            state.kit_fetch = None;
            state.kit = Some(status.clone());
        }
        CoreEvent::Api(ApiResult::RecoveryKitCreated(kit)) => {
            state.kit_creating = false;
            state.kit_offered = false;
            state.kit_confirm = false;
            state.kit = Some(RecoveryKitStatus {
                has_recovery_kit: true,
                created_at: Some(kit.created_at),
            });
            state.kit_modal = Some(RecoveryKitModal {
                key: kit.recovery_key.clone(),
                created_at: kit.created_at,
                saved: false,
                replaced: state.kit_replaces,
            });
        }
        // The server ended the other sessions and deleted the kit (Settings spec §8.2): the
        // page offers a new one, and the alert shows again.
        CoreEvent::Api(ApiResult::PasswordChanged) => {
            state.password = None;
            admin.toast = Some(t(PASSWORD_CHANGED).to_owned());
            state.kit = Some(RecoveryKitStatus {
                has_recovery_kit: false,
                created_at: None,
            });
            state.kit_reminder_dismissed = false;
        }
        CoreEvent::EffectFailed { id, .. } if state.kit_fetch == Some(*id) => {
            state.kit_fetch = None;
        }
        _ => {}
    }
    for AccountOutcome { request, outcome } in outcomes {
        on_outcome(state, request, outcome, ctx, admin);
    }
}

fn on_action(
    state: &mut AccountState,
    action: &AccountAction,
    ctx: &AccountCtx<'_>,
    admin: &mut Admin,
    effects: &mut Effects<'_>,
) {
    match action {
        AccountAction::OpenPassword => {
            if ctx.session.username_sign_in && state.password.is_none() {
                state.password = Some(PasswordModal::default());
            }
        }
        AccountAction::ClosePassword => state.password = None,
        AccountAction::SubmitPassword {
            new_password,
            confirm,
        } => {
            let Some(modal) = state.password.as_mut() else {
                return;
            };
            if modal.submitting {
                return;
            }
            if let Err(error) =
                check_password(new_password.0.expose_secret(), confirm.0.expose_secret())
            {
                modal.error = Some(error);
                return;
            }
            modal.error = None;
            modal.submitting = true;
            sudo::send(
                &mut admin.sudo,
                effects,
                ApiRequest::ChangePassword {
                    new_password: new_password.0.clone(),
                    sudo: None,
                },
            );
        }
        // `status?.hasRecoveryKit === false ? create : confirmNewRecoveryKit`.
        AccountAction::CreateKit => {
            if state.kit_creating || !ctx.session.username_sign_in {
                return;
            }
            if state
                .kit
                .as_ref()
                .is_some_and(|status| !status.has_recovery_kit)
            {
                create_kit(state, admin, effects);
            } else {
                state.kit_confirm = true;
            }
        }
        AccountAction::CreateKitFromReminder => {
            if !state.kit_creating && ctx.session.username_sign_in {
                create_kit(state, admin, effects);
            }
        }
        AccountAction::ConfirmNewKit => {
            if state.kit_confirm && !state.kit_creating {
                create_kit(state, admin, effects);
            }
        }
        AccountAction::CancelNewKit => state.kit_confirm = false,
        AccountAction::SetKitSaved(saved) => {
            if let Some(modal) = state.kit_modal.as_mut() {
                modal.saved = *saved;
            }
        }
        AccountAction::CloseKit => {
            if state.kit_modal.as_ref().is_some_and(|modal| modal.saved) {
                state.kit_modal = None;
            }
        }
        AccountAction::DismissKitReminder => state.kit_reminder_dismissed = true,
        AccountAction::OpenDisable => {
            state.danger = Some(DangerModal::Disable {
                submitting: false,
                error: None,
            });
        }
        AccountAction::ConfirmDisable => {
            if let Some(DangerModal::Disable { submitting, error }) = state.danger.as_mut()
                && !*submitting
            {
                *submitting = true;
                *error = None;
                sudo::send(
                    &mut admin.sudo,
                    effects,
                    ApiRequest::DisableAccount { sudo: None },
                );
            }
        }
        AccountAction::OpenDelete => {
            let owned = owned_guilds(ctx);
            state.danger = Some(if owned.is_empty() {
                DangerModal::Delete {
                    submitting: false,
                    error: None,
                }
            } else {
                DangerModal::OwnsCommunities(owned)
            });
        }
        AccountAction::ConfirmDelete => {
            if let Some(DangerModal::Delete { submitting, error }) = state.danger.as_mut()
                && !*submitting
            {
                *submitting = true;
                *error = None;
                sudo::send(
                    &mut admin.sudo,
                    effects,
                    ApiRequest::DeleteAccount { sudo: None },
                );
            }
        }
        AccountAction::CloseDanger => state.danger = None,
    }
}

fn create_kit(state: &mut AccountState, admin: &mut Admin, effects: &mut Effects<'_>) {
    state.kit_creating = true;
    // `currentUserHasRecoveryKit`: the known status, else `true` (`RecoveryKitCommands.ts:60-68`).
    state.kit_replaces = state
        .kit
        .as_ref()
        .is_none_or(|status| status.has_recovery_kit);
    sudo::send(
        &mut admin.sudo,
        effects,
        ApiRequest::CreateRecoveryKit { sudo: None },
    );
}

/// The recovery kit offered right after a sign-up on a username instance (#1352): created
/// with the new account's `password` and shown as the Settings page's new kit is
/// (`AuthRegisterFormCore.tsx` `createRecoveryKitWithPasswordAndOpen`). A new account has no
/// kit to replace.
pub(crate) fn offer_signup_kit(
    state: &mut AccountState,
    password: SecretString,
    admin: &mut Admin,
    effects: &mut Effects<'_>,
) {
    state.kit_creating = true;
    state.kit_replaces = false;
    state.kit_offered = true;
    sudo::send(
        &mut admin.sudo,
        effects,
        ApiRequest::CreateRecoveryKit {
            sudo: Some(sudo::SudoAnswer::Password(password)),
        },
    );
}

/// The communities the user owns (`Guilds.getOwnedGuilds`), by id.
pub(crate) fn owned_guilds(ctx: &AccountCtx<'_>) -> Vec<OwnedGuild> {
    let Some(me) = ctx.session.user() else {
        return Vec::new();
    };
    let mut owned: Vec<OwnedGuild> = ctx
        .guilds
        .by_id
        .values()
        .filter(|record| record.guild.owner_id == me.id)
        .map(|record| OwnedGuild {
            id: record.guild.id,
            name: record.guild.name.clone(),
            icon: record.guild.icon.clone(),
        })
        .collect();
    owned.sort_by_key(|guild| guild.id);
    owned
}

fn on_outcome(
    state: &mut AccountState,
    request: &ApiRequest,
    outcome: &SudoOutcome,
    ctx: &AccountCtx<'_>,
    admin: &mut Admin,
) {
    let failure = match outcome {
        SudoOutcome::Done => return,
        SudoOutcome::Failed(error) => Some(error),
        SudoOutcome::Abandoned => None,
    };
    match request {
        ApiRequest::ChangePassword { .. } => {
            if let Some(modal) = state.password.as_mut() {
                modal.submitting = false;
                if let Some(error) = failure {
                    modal.error =
                        Some(PasswordError::Server(error_text(error, &error.to_string())));
                }
            }
        }
        ApiRequest::CreateRecoveryKit { .. } => {
            state.kit_creating = false;
            let offered = std::mem::take(&mut state.kit_offered);
            if let Some(error) = failure {
                state.kit_confirm = false;
                admin.toast = Some(if offered {
                    t(SIGNUP_KIT_ERROR).to_owned()
                } else {
                    error_text(error, t(RECOVERY_KIT_ERROR))
                });
            }
        }
        ApiRequest::DisableAccount { .. } => {
            if let Some(DangerModal::Disable { submitting, error }) = state.danger.as_mut() {
                *submitting = false;
                *error = failure.map(|failure| error_text(failure, &failure.to_string()));
            }
        }
        ApiRequest::DeleteAccount { .. } => {
            // The server's own refusal while the user owns a community: the warning, with
            // the names this client knows.
            if failure.is_some_and(|error| has_code(error, fluxer_proto::errors::USER_OWNS_GUILDS))
                && !owned_guilds(ctx).is_empty()
            {
                state.danger = Some(DangerModal::OwnsCommunities(owned_guilds(ctx)));
            } else if let Some(DangerModal::Delete { submitting, error }) = state.danger.as_mut() {
                *submitting = false;
                *error = failure.map(|failure| error_text(failure, &failure.to_string()));
            }
        }
        _ => {}
    }
}

/// The address with every character before the `@` replaced by `*` (`maskEmail`,
/// `account_security_tab/AccountTab.tsx:47-51`).
#[must_use]
pub fn mask_email(email: &str) -> String {
    let (name, domain) = email.split_once('@').unwrap_or((email, ""));
    let mut masked: String = name.chars().map(|_| '*').collect();
    masked.push('@');
    // `split('@')` keeps only the part up to a second `@`.
    masked.push_str(domain.split('@').next().unwrap_or_default());
    masked
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn check_password_counts_characters_and_compares() {
        assert_eq!(check_password("short", "short"), Err(PasswordError::Length));
        assert_eq!(
            check_password("long enough", "long enougH"),
            Err(PasswordError::Mismatch)
        );
        assert_eq!(check_password("long enough", "long enough"), Ok(()));
        // Eight characters of two bytes each are eight characters.
        assert_eq!(check_password("éééééééé", "éééééééé"), Ok(()));
        let long = "x".repeat(PASSWORD_MAX + 1);
        assert_eq!(check_password(&long, &long), Err(PasswordError::Length));
        let max = "x".repeat(PASSWORD_MAX);
        assert_eq!(check_password(&max, &max), Ok(()));
    }

    #[test]
    fn mask_email_hides_the_name_only() {
        assert_eq!(mask_email("someone@example.com"), "*******@example.com");
        assert_eq!(mask_email("é@x"), "*@x");
    }

    #[test]
    fn typed_debugs_as_its_name() {
        let typed = Typed::new("EXAMPLE-PASSWORD");
        assert_eq!(format!("{typed:?}"), "Typed(..)");
        assert_eq!(typed, Typed::new("EXAMPLE-PASSWORD"));
    }
}
