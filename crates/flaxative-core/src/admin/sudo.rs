//! The identity check (spec §3.9, §6.2 "Sudo", §12): a request the server refuses with
//! `SUDO_MODE_REQUIRED` is held while the user answers with their password or an
//! authenticator code, then sent again with the answer.
//!
//! The answer passes through one action into one request and is dropped: it is never kept
//! in [`App`], persisted or logged. The sudo token is the runtime's; the store only learns
//! until when the runtime holds one ([`CoreEvent::SudoToken`]).
//!
//! The machine is the original's `runWithSudoEscalation` (`RestTransport.ts`) over the
//! store's effects: every sudo-capable request goes out through [`send`], which remembers it
//! (without any answer) by its [`EffectId`]; a `SUDO_MODE_REQUIRED` refusal of one opens the
//! prompt holding it; [`SudoAction::Submit`] sends it again unchanged plus the answer; a
//! wrong answer (a verification field's code, which `fluxer-api` lifts out of the
//! `INVALID_FORM_BODY`) shows that field's message and asks again, at most
//! [`MAX_REPROMPTS`] times, then the action fails; [`SudoAction::Cancel`] fails it quietly.
//! The module that sent the request, its [`Owner`], learns the outcome: `admin::guild`
//! through `guild::resume_held` / `guild::release_held`, `profile_edit` (a username change,
//! Profile spec §6.4) through the outcomes it takes with [`Sudo::take_profile_outcomes`], and
//! the account (Settings spec §8.1: the account, security and privacy requests) through the
//! [`AccountOutcome`]s the settings reducer takes with [`Sudo::take_account_outcomes`].

use std::collections::BTreeMap;
use std::fmt;

use flaxative_i18n::{msg, t};
use fluxer_proto::Timestamp;
use fluxer_proto::errors::validation::{INVALID_MFA_CODE, INVALID_PASSWORD};
use fluxer_proto::models::{Secret, SudoVerification, UserPrivate};
use secrecy::{ExposeSecret, SecretString};

use super::{Admin, AdminAction, AdminCtx, guild};
use crate::app::App;
use crate::chat::Confirm;
use crate::effect::{ApiRequest, Effects};
use crate::error::CoreError;
use crate::event::{ApiResult, CoreEvent, UserAction};
use crate::ids::EffectId;

/// "Verify it's you" (`VERIFY_IT_S_YOU_DESCRIPTOR`, `SudoVerificationModal.tsx`).
pub const VERIFY_ITS_YOU: &str = msg!("Verify it's you");
/// The modal's description (`SudoVerificationModal.tsx`).
pub const SUDO_DESCRIPTION: &str = msg!("For your security, please confirm it's you to continue.");
/// The password field's label (`PASSWORD_DESCRIPTOR`).
pub const PASSWORD: &str = msg!("Password");
/// The code field's label (`AUTHENTICATOR_CODE_DESCRIPTOR`).
pub const AUTHENTICATOR_CODE: &str = msg!("Authenticator code");
/// The code field's placeholder (`MESSAGE_6_DIGIT_CODE_DESCRIPTOR`).
pub const CODE_PLACEHOLDER: &str = msg!("6-digit code");
/// "Continue" (`VERIFY_DESCRIPTOR`).
pub const VERIFY: &str = msg!("Verify");
/// The secondary button, and the only one when no method is available.
pub const CANCEL: &str = msg!("Cancel");
/// An empty password (`ENTER_YOUR_PASSWORD_DESCRIPTOR`).
pub const ENTER_YOUR_PASSWORD: &str = msg!("Enter your password.");
/// An empty code (`ENTER_THE_CODE_FROM_YOUR_AUTHENTICATOR_APP_DESCRIPTOR`).
pub const ENTER_THE_CODE: &str = msg!("Enter the code from your authenticator app.");
/// A wrong answer whose refusal has no message of its own (`VERIFICATION_FAILED_DESCRIPTOR`).
pub const VERIFICATION_FAILED: &str = msg!("Verification failed");
/// The title when the account has no method this client offers.
pub const NO_METHODS_TITLE: &str = msg!("No verification methods available");
/// Its body, the self-hosted wording (`RuntimeConfig.isSelfHosted()`).
pub const NO_METHODS_BODY: &str = msg!(
    "Your account requires multi-factor authentication, but no supported methods are set up on this device. Sign in on a device with your authenticator app or security key, or contact the administrators of this instance."
);

/// How many times a wrong answer asks again before the action fails (spec §3.9).
pub const MAX_REPROMPTS: u8 = 2;

/// `PASSWORD_NOT_SET` (`ValidationErrorCodes.ts`): a password answer from an account that
/// has none.
const PASSWORD_NOT_SET: &str = "PASSWORD_NOT_SET";

/// The identity check's state (spec §6.1).
#[derive(Clone, Debug, Default)]
pub struct Sudo {
    /// The prompt, when a request is waiting for the user's answer.
    pub prompt: Option<SudoPrompt>,
    /// Until when the runtime holds a sudo token, as it last said.
    pub token_valid_until: Option<Timestamp>,
    /// The sudo-capable requests on their way, by effect, kept without their answer.
    pub(crate) sent: BTreeMap<EffectId, Sent>,
    /// How the requests of `profile_edit` fared since it last looked (it runs after the
    /// administration reducers, on the same event).
    profile: Vec<ProfileOutcome>,
    /// How the account's requests fared since the settings reducer last looked.
    account: Vec<AccountOutcome>,
}

/// Who sent a sudo-capable request, and so learns how the identity check ended for it.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Owner {
    /// The community settings: `UpdateGuild`, `DeleteGuild`, `TransferOwnership`.
    Guild,
    /// Settings → Profile: `UpdateProfile` (a username change).
    Profile,
    /// The user settings' account, security and privacy requests (Settings spec §8, §9.4).
    Account,
}

impl Owner {
    fn of(req: &ApiRequest) -> Self {
        match req {
            ApiRequest::UpdateProfile { .. } => Self::Profile,
            ApiRequest::ChangePassword { .. }
            | ApiRequest::CreateRecoveryKit { .. }
            | ApiRequest::LogoutSessions { .. }
            | ApiRequest::EnableTotp { .. }
            | ApiRequest::DisableTotp { .. }
            | ApiRequest::FetchBackupCodes { .. }
            | ApiRequest::RenamePasskey { .. }
            | ApiRequest::DeletePasskey { .. }
            | ApiRequest::DisableAccount { .. }
            | ApiRequest::DeleteAccount { .. }
            | ApiRequest::BulkDeleteMyMessages { .. } => Self::Account,
            _ => Self::Guild,
        }
    }
}

/// How an account request sent through the identity check ended (Settings spec §8.1). A
/// refusal the check takes over and a resend with the answer are not outcomes: the request is
/// still on its way.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum SudoOutcome {
    /// The server took it.
    Done,
    /// The server refused it, or refused the answer too many times.
    Failed(CoreError),
    /// Given up quietly: the identity check was cancelled, or another request's refusal
    /// replaced its prompt.
    Abandoned,
}

/// An account request's outcome, with the request as kept (never with an answer).
#[derive(Clone, Debug)]
pub struct AccountOutcome {
    pub request: ApiRequest,
    pub outcome: SudoOutcome,
}

/// How a request of `profile_edit` sent through [`send`] ended. A refusal the identity
/// check takes over (the prompt opens) and a resend with the answer are not outcomes: the
/// request is still on its way.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) enum ProfileOutcome {
    /// The server took it (`ProfileSaved`).
    Done,
    /// The server refused it, or refused the answer too many times.
    Failed(CoreError),
    /// Given up quietly: the identity check was cancelled, or another request's refusal
    /// replaced its prompt.
    Abandoned,
}

/// A sudo-capable request on its way.
#[derive(Clone, Debug)]
pub(crate) struct Sent {
    /// The request as first sent: `sudo: None`, whatever answer went with it.
    request: ApiRequest,
    /// It carries an answer to the identity check.
    answered: bool,
}

/// A request held for the identity check.
#[derive(Clone, Debug)]
pub struct SudoPrompt {
    /// The request refused, sent again unchanged with the answer.
    pub request: Box<ApiRequest>,
    /// How the user can answer, from the account.
    pub methods: Vec<SudoMethod>,
    /// The field error of the last answer, in the original's words.
    pub error: Option<String>,
    /// Answers refused so far.
    pub attempts: u8,
}

/// A way to answer the identity check (password and authenticator now; the rest is
/// sub-project 10's).
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum SudoMethod {
    Password,
    Totp,
}

/// The user's answer to the identity check. `Debug` prints `…` for the secret, and it is
/// not `Serialize`: it reaches the server only through [`SudoAnswer::into_verification`].
#[derive(Clone)]
pub enum SudoAnswer {
    /// The account password.
    Password(SecretString),
    /// A code from an authenticator app.
    Totp(SecretString),
}

impl SudoAnswer {
    /// The verification fields merged into the request body (`SudoVerificationSchema`),
    /// for the runtime.
    #[must_use]
    pub fn into_verification(self) -> SudoVerification {
        match self {
            Self::Password(password) => {
                SudoVerification::password(Secret::new(password.expose_secret()))
            }
            Self::Totp(code) => SudoVerification::totp(Secret::new(code.expose_secret())),
        }
    }

    /// The method this answer uses.
    #[must_use]
    pub fn method(&self) -> SudoMethod {
        match self {
            Self::Password(_) => SudoMethod::Password,
            Self::Totp(_) => SudoMethod::Totp,
        }
    }
}

impl fmt::Debug for SudoAnswer {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Password(_) => f.write_str("Password(…)"),
            Self::Totp(_) => f.write_str("Totp(…)"),
        }
    }
}

/// The identity check modal. Not comparable: it may carry a secret.
#[derive(Clone, Debug)]
pub enum SudoAction {
    /// "Continue" with the password or the code.
    Submit(SudoAnswer),
    /// "Cancel", the X, Escape: the held request fails quietly.
    Cancel,
}

/// What the identity check modal shows (`SudoVerificationModal.tsx`).
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct SudoModel {
    /// "Verify it's you".
    pub title: &'static str,
    pub description: &'static str,
    /// The field shown: the password, or the authenticator code; `None` when the account
    /// has no method this client offers.
    pub method: Option<SudoMethod>,
    /// The field's label.
    pub field_label: Option<&'static str>,
    /// The field's placeholder (the code's only).
    pub placeholder: Option<&'static str>,
    /// Title and body shown in place of the field when there is no method.
    pub unavailable: Option<(&'static str, &'static str)>,
    /// Under the field: the last answer's refusal, or an empty field's text.
    pub error: Option<String>,
    /// An answer is out: the primary button spins, Cancel is disabled.
    pub submitting: bool,
    pub cancel: &'static str,
    /// The primary button; `None` with no method (only "Cancel" then).
    pub submit: Option<&'static str>,
}

/// The identity check modal, while a request waits for it.
#[must_use]
pub fn model(app: &App) -> Option<SudoModel> {
    let sudo = &app.admin.sudo;
    let prompt = sudo.prompt.as_ref()?;
    let method = prompt.methods.first().copied();
    Some(SudoModel {
        title: t(VERIFY_ITS_YOU),
        description: t(SUDO_DESCRIPTION),
        method,
        field_label: method.map(|method| {
            t(match method {
                SudoMethod::Password => PASSWORD,
                SudoMethod::Totp => AUTHENTICATOR_CODE,
            })
        }),
        placeholder: (method == Some(SudoMethod::Totp)).then(|| t(CODE_PLACEHOLDER)),
        unavailable: method
            .is_none()
            .then(|| (t(NO_METHODS_TITLE), t(NO_METHODS_BODY))),
        error: prompt.error.clone(),
        submitting: sudo.submitting(),
        cancel: t(CANCEL),
        submit: method.map(|_| t(VERIFY)),
    })
}

/// Whether a sudo-capable request would ask for the identity check now: the runtime holds
/// no token, or its token's 4.5 minutes (`AuthSudo.ts`) are over at the store's clock.
#[must_use]
pub fn prompt_expected(app: &App) -> bool {
    app.admin
        .sudo
        .token_valid_until
        .is_none_or(|until| until <= app.notif_settings.now())
}

impl Sudo {
    /// The sudo-capable requests on their way, as kept: never with an answer.
    pub fn kept_requests(&self) -> impl Iterator<Item = &ApiRequest> {
        self.sent.values().map(|sent| &sent.request)
    }

    /// The outcomes of `profile_edit`'s requests since the last call, oldest first.
    pub(crate) fn take_profile_outcomes(&mut self) -> Vec<ProfileOutcome> {
        std::mem::take(&mut self.profile)
    }

    /// The outcomes of the account's requests since the last call, oldest first.
    pub(crate) fn take_account_outcomes(&mut self) -> Vec<AccountOutcome> {
        std::mem::take(&mut self.account)
    }

    fn push_account(&mut self, request: &ApiRequest, outcome: SudoOutcome) {
        self.account.push(AccountOutcome {
            request: with_answer(request, None),
            outcome,
        });
    }

    /// An answer is on its way.
    fn submitting(&self) -> bool {
        self.prompt.is_some() && self.sent.values().any(|sent| sent.answered)
    }
}

/// How the account can answer (`deriveMethodsFromCurrentUser`): the authenticator code when
/// it has two-factor authentication (no password then, as the original's `secondFactor`),
/// else the password; nothing without a user. Passkeys, backup and e-mail codes are
/// sub-project 10's (spec §13).
fn methods(user: Option<&UserPrivate>) -> Vec<SudoMethod> {
    match user {
        Some(user) if user.mfa_enabled => vec![SudoMethod::Totp],
        Some(_) => vec![SudoMethod::Password],
        None => Vec::new(),
    }
}

/// Sends `req`; a sudo-capable one is remembered (without any answer) so that a
/// `SUDO_MODE_REQUIRED` refusal of it can open the identity check.
pub(crate) fn send(sudo: &mut Sudo, effects: &mut Effects<'_>, req: ApiRequest) -> EffectId {
    let capable = req.is_sudo_capable();
    let answered = answer_of(&req).is_some();
    let kept = capable.then(|| with_answer(&req, None));
    let id = effects.api(req);
    if let Some(request) = kept {
        sudo.sent.insert(id, Sent { request, answered });
    }
    id
}

/// Whether the failure of `id` is the identity check's to handle (it holds the request, or
/// fails it itself): a `SUDO_MODE_REQUIRED`, or a wrong answer to an answered request.
pub(crate) fn holds_on_failure(sudo: &Sudo, id: EffectId, error: &CoreError) -> bool {
    sudo.sent
        .get(&id)
        .is_some_and(|sent| is_sudo_required(error) || (sent.answered && is_wrong_answer(error)))
}

fn is_sudo_required(error: &CoreError) -> bool {
    matches!(
        error,
        CoreError::Http { code: Some(code), .. } if code == fluxer_proto::errors::SUDO_MODE_REQUIRED
    )
}

/// `isSudoVerificationFailure`: the refusal names a verification field. `fluxer-api` decides
/// that by the field's path on the sudo-capable routes and reports it as that field's
/// verification code, whatever code the server gave the entry (#724).
fn is_wrong_answer(error: &CoreError) -> bool {
    matches!(
        error,
        CoreError::Http { code: Some(code), .. }
            if [INVALID_PASSWORD, INVALID_MFA_CODE, PASSWORD_NOT_SET].contains(&code.as_str())
    )
}

fn answer_of(req: &ApiRequest) -> Option<&SudoAnswer> {
    match req {
        ApiRequest::UpdateGuild { sudo, .. }
        | ApiRequest::DeleteGuild { sudo, .. }
        | ApiRequest::TransferOwnership { sudo, .. }
        | ApiRequest::UpdateProfile { sudo, .. }
        | ApiRequest::ChangePassword { sudo, .. }
        | ApiRequest::CreateRecoveryKit { sudo }
        | ApiRequest::LogoutSessions { sudo, .. }
        | ApiRequest::EnableTotp { sudo, .. }
        | ApiRequest::DisableTotp { sudo, .. }
        | ApiRequest::FetchBackupCodes { sudo, .. }
        | ApiRequest::RenamePasskey { sudo, .. }
        | ApiRequest::DeletePasskey { sudo, .. }
        | ApiRequest::DisableAccount { sudo }
        | ApiRequest::DeleteAccount { sudo }
        | ApiRequest::BulkDeleteMyMessages { sudo, .. } => sudo.as_ref(),
        _ => None,
    }
}

/// `req` with `answer` in place of whatever answer it had (`mergeBody`).
fn with_answer(req: &ApiRequest, answer: Option<SudoAnswer>) -> ApiRequest {
    let mut req = req.clone();
    match &mut req {
        ApiRequest::UpdateGuild { sudo, .. }
        | ApiRequest::DeleteGuild { sudo, .. }
        | ApiRequest::TransferOwnership { sudo, .. }
        | ApiRequest::UpdateProfile { sudo, .. }
        | ApiRequest::ChangePassword { sudo, .. }
        | ApiRequest::CreateRecoveryKit { sudo }
        | ApiRequest::LogoutSessions { sudo, .. }
        | ApiRequest::EnableTotp { sudo, .. }
        | ApiRequest::DisableTotp { sudo, .. }
        | ApiRequest::FetchBackupCodes { sudo, .. }
        | ApiRequest::RenamePasskey { sudo, .. }
        | ApiRequest::DeletePasskey { sudo, .. }
        | ApiRequest::DisableAccount { sudo }
        | ApiRequest::DeleteAccount { sudo }
        | ApiRequest::BulkDeleteMyMessages { sudo, .. } => *sudo = answer,
        _ => {}
    }
    req
}

/// Whether `result` answers `req`.
fn answers(result: &ApiResult, req: &ApiRequest) -> bool {
    match (result, req) {
        (ApiResult::GuildUpdated(guild), ApiRequest::UpdateGuild { guild_id, .. })
        | (
            ApiResult::OwnershipTransferred(guild),
            ApiRequest::TransferOwnership { guild_id, .. },
        ) => guild.id == *guild_id,
        (ApiResult::GuildDeleted { guild_id: done }, ApiRequest::DeleteGuild { guild_id, .. }) => {
            done == guild_id
        }
        // Only a username change goes through `send`: the form's saves go out plainly, and
        // the username modal opens only while the form is clean (spec §6.4).
        (ApiResult::ProfileSaved(_), ApiRequest::UpdateProfile { .. })
        | (ApiResult::PasswordChanged, ApiRequest::ChangePassword { .. })
        | (ApiResult::RecoveryKitCreated(_), ApiRequest::CreateRecoveryKit { .. })
        | (ApiResult::SessionsLoggedOut, ApiRequest::LogoutSessions { .. })
        | (ApiResult::TotpEnabled(_), ApiRequest::EnableTotp { .. })
        | (ApiResult::TotpDisabled, ApiRequest::DisableTotp { .. })
        | (ApiResult::BackupCodes(_), ApiRequest::FetchBackupCodes { .. })
        | (ApiResult::AccountDisabled, ApiRequest::DisableAccount { .. })
        | (ApiResult::AccountDeleted(_), ApiRequest::DeleteAccount { .. })
        | (ApiResult::MessagesDeletionRequested, ApiRequest::BulkDeleteMyMessages { .. }) => true,
        (ApiResult::PasskeyRenamed { id: done }, ApiRequest::RenamePasskey { id, .. })
        | (ApiResult::PasskeyDeleted { id: done }, ApiRequest::DeletePasskey { id, .. }) => {
            done == id
        }
        _ => false,
    }
}

/// The identity check: the refusals and answers of the requests [`send`] remembers, the
/// modal's actions, the token the runtime reports.
pub(crate) fn reduce(
    admin: &mut Admin,
    event: &CoreEvent,
    ctx: &AdminCtx<'_>,
    _confirm: &mut Option<Confirm>,
    effects: &mut Effects<'_>,
) {
    match event {
        CoreEvent::User(UserAction::Admin(AdminAction::Sudo(SudoAction::Submit(answer)))) => {
            on_submit(admin, answer, effects);
        }
        // A held guild request was released quietly by `guild`, which saw the cancel first;
        // a held username change is released here. An answer already out goes on, and its
        // outcome is quiet too.
        CoreEvent::User(UserAction::Admin(AdminAction::Sudo(SudoAction::Cancel))) => {
            if let Some(prompt) = admin.sudo.prompt.take() {
                match Owner::of(&prompt.request) {
                    Owner::Profile => admin.sudo.profile.push(ProfileOutcome::Abandoned),
                    Owner::Account => admin
                        .sudo
                        .push_account(&prompt.request, SudoOutcome::Abandoned),
                    Owner::Guild => {}
                }
            }
        }
        CoreEvent::EffectFailed { id, error } => on_failure(admin, *id, error, ctx),
        CoreEvent::Api(result) => on_answer(&mut admin.sudo, result),
        CoreEvent::SudoToken { valid_until } => {
            admin.sudo.token_valid_until = Some(*valid_until);
            // `handleTokenReceived`: a token for the answer out closes the modal.
            if admin.sudo.submitting() {
                admin.sudo.prompt = None;
            }
        }
        _ => {}
    }
}

fn on_submit(admin: &mut Admin, answer: &SudoAnswer, effects: &mut Effects<'_>) {
    let submitting = admin.sudo.submitting();
    let Some(prompt) = admin.sudo.prompt.as_mut() else {
        return;
    };
    if submitting || prompt.methods.is_empty() {
        return;
    }
    let empty = match answer {
        SudoAnswer::Password(secret) | SudoAnswer::Totp(secret) => {
            secret.expose_secret().trim().is_empty()
        }
    };
    if empty {
        prompt.error = Some(
            t(match answer.method() {
                SudoMethod::Password => ENTER_YOUR_PASSWORD,
                SudoMethod::Totp => ENTER_THE_CODE,
            })
            .to_owned(),
        );
        return;
    }
    prompt.error = None;
    let replay = with_answer(&prompt.request, Some(answer.clone()));
    let owner = Owner::of(&replay);
    let id = send(&mut admin.sudo, effects, replay);
    match owner {
        Owner::Guild => guild::resume_held(admin, id),
        // The username modal keeps saving, and the account's modals keep waiting: their
        // request is still on its way.
        Owner::Profile | Owner::Account => {}
    }
}

/// The identity check gave up the held `request`: refused with `error`, or quietly (`None`).
fn release(admin: &mut Admin, request: &ApiRequest, error: Option<&CoreError>, ctx: &AdminCtx<'_>) {
    match Owner::of(request) {
        Owner::Guild => guild::release_held(admin, error, ctx),
        Owner::Profile => {
            admin
                .sudo
                .profile
                .push(error.map_or(ProfileOutcome::Abandoned, |error| {
                    ProfileOutcome::Failed(error.clone())
                }))
        }
        Owner::Account => admin.sudo.push_account(
            request,
            error.map_or(SudoOutcome::Abandoned, |error| {
                SudoOutcome::Failed(error.clone())
            }),
        ),
    }
}

fn on_failure(admin: &mut Admin, id: EffectId, error: &CoreError, ctx: &AdminCtx<'_>) {
    let Some(sent) = admin.sudo.sent.remove(&id) else {
        return;
    };
    let owner = Owner::of(&sent.request);
    let required = is_sudo_required(error);
    let wrong = sent.answered && is_wrong_answer(error);
    if !required && !wrong {
        // Any other refusal: the module that sent it shows it (`guild` saw it first;
        // `profile_edit` is told); an answered one closes the modal (`onFailure` then the
        // error thrown to the caller).
        if sent.answered {
            admin.sudo.prompt = None;
        }
        match owner {
            Owner::Profile => admin
                .sudo
                .profile
                .push(ProfileOutcome::Failed(error.clone())),
            Owner::Account => admin
                .sudo
                .push_account(&sent.request, SudoOutcome::Failed(error.clone())),
            Owner::Guild => {}
        }
        return;
    }
    if !sent.answered {
        // A first refusal: forget any token (`Sudo.invalidate`) and ask. A prompt already
        // open for another request is replaced (as the original's) and that request given
        // up quietly: by `guild` itself when both are its own (it saw the refusal first and
        // holds this one), here when the two belong to different owners.
        if let Some(previous) = admin.sudo.prompt.take()
            && Owner::of(&previous.request) != owner
        {
            release(admin, &previous.request, None, ctx);
        }
        admin.sudo.token_valid_until = None;
        admin.sudo.prompt = Some(SudoPrompt {
            request: Box::new(sent.request),
            methods: methods(ctx.session.user()),
            error: None,
            attempts: 0,
        });
        return;
    }
    // A refused answer. Cancelled meanwhile: the action ends quietly.
    let Some(prompt) = admin.sudo.prompt.as_mut() else {
        release(admin, &sent.request, None, ctx);
        return;
    };
    prompt.attempts = prompt.attempts.saturating_add(1);
    if prompt.attempts > MAX_REPROMPTS {
        admin.sudo.prompt = None;
        release(admin, &sent.request, Some(error), ctx);
        return;
    }
    prompt.error = Some(match error {
        CoreError::Http { message, .. } if wrong && !message.trim().is_empty() => message.clone(),
        _ => t(VERIFICATION_FAILED).to_owned(),
    });
}

/// A sudo-capable request went through: it is forgotten, and the modal closes if it was
/// the answer's.
fn on_answer(sudo: &mut Sudo, result: &ApiResult) {
    let Some(id) = sudo
        .sent
        .iter()
        .find(|(_, sent)| answers(result, &sent.request))
        .map(|(id, _)| *id)
    else {
        return;
    };
    let Some(sent) = sudo.sent.remove(&id) else {
        return;
    };
    if sent.answered {
        sudo.prompt = None;
    }
    match Owner::of(&sent.request) {
        Owner::Profile => sudo.profile.push(ProfileOutcome::Done),
        Owner::Account => sudo.push_account(&sent.request, SudoOutcome::Done),
        Owner::Guild => {}
    }
}
