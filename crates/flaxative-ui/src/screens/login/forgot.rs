//! "Forgot your password?" of the login screen (#1350), cloned from the original's
//! `fork:fluxer_app/src/features/auth/components/pages/RecoverAccountPage.tsx` (the recovery
//! kit) and `ResetPasswordPage.tsx` (a reset link), with the new key shown as
//! `components/modals/RecoveryKitModal.tsx` shows it (reason `recovered`).
//!
//! - **The kit's page** (instances where people sign in with a username): "Recover your
//!   account", Username, Recovery key, New password, Confirm new password, "Reset password",
//!   the hint about an admin's link, then "I have a reset link from an admin" (this client's:
//!   the web app opens such a link itself) and "Back to sign-in".
//! - **The link's page**: the link is pasted ("Reset link", "Continue"; the web app reads it
//!   from its address bar instead), checked ("Verifying your reset link…"), then "Set new
//!   password" with New password and Confirm new password, or "Reset link invalid or
//!   expired", with "Request a new reset link" on an instance that sends email.
//! - **The email page** (instances where people sign in with an email address and email is
//!   sent, #1461; `ForgotPasswordPage.tsx`, `flow/ForgotPasswordForm.tsx`): "Forgot your
//!   password?", Email, "Send reset link" (`POST /auth/forgot`), then "Check your email" and
//!   "Return to sign-in". The emailed link is pasted on the link's page ("I have a reset
//!   link", this client's: the web app opens the link itself).
//! - **The new key** after a recovery: "Your recovery kit", the recovered text, the key in
//!   groups, the warning, "Copy", the tick and "Done", which signs the account in.
//!
//! Every secret typed here (the key, the passwords, the link) lives in [`ForgotForm`] as a
//! [`SecretString`], leaves it only in its action, is never in `Debug`, and is forgotten when
//! the page closes or the account signs in. See `docs/parity/forgot-password.md`.

use std::fmt;

use flaxative_core::recovery::{
    self, KitForm, LinkError, LinkStep, Page, PasswordProblem, RecoveryAction,
};
use flaxative_core::settings::account::PASSWORD_LENGTH;
use flaxative_core::{App, Auth, RegistrationError, UserAction};
use flaxative_i18n::{msg, t, tf};
use iced::widget::{Column, column, container, space, text};
use iced::{Border, Center, Fill, Pixels};
use secrecy::{ExposeSecret, SecretString};

use super::Message as LoginMessage;
use super::register::rate_limited;
use super::{CAPTCHA_MESSAGE, CONTACTING, Form, UNREACHABLE, centred, title};
use crate::Element;
use crate::screens::settings::recovery_kit_modal::{self, KitMessages};
use crate::theme::Theme;
use crate::theme::fonts::FONT_MONO;
use crate::theme::palette;
use crate::widgets::{button, modal, text_input};

/// Widget id of the first input of a page (Username, the link, New password).
pub const FIRST_INPUT: &str = "forgot.first";

/// `FORGOT_YOUR_PASSWORD_DESCRIPTOR` (`AuthMessageDescriptors.ts:5-8`): the link under the
/// sign-in form's password (`AuthLoginLayout.tsx:1085-1101`).
pub const FORGOT_YOUR_PASSWORD: &str = msg!("Forgot your password?");
/// `BACK_TO_SIGN_IN_DESCRIPTOR` (`CommonMessageDescriptors.ts:99-102`).
pub const BACK_TO_SIGN_IN: &str = msg!("Back to sign-in");
/// `RECOVER_ACCOUNT_DESCRIPTOR` (`RecoverAccountPage.tsx`).
pub const RECOVER_TITLE: &str = msg!("Recover your account");
/// `RecoverAccountPage.tsx`, `.description`.
pub const RECOVER_DESCRIPTION: &str = msg!(
    "Enter your username and the recovery key from your recovery kit, then choose a new password."
);
/// `USERNAME_DESCRIPTOR` (`CommonMessageDescriptors.ts:580-583`).
pub const USERNAME: &str = msg!("Username");
/// `RECOVERY_KEY_DESCRIPTOR` (`RecoverAccountPage.tsx`).
pub const RECOVERY_KEY: &str = msg!("Recovery key");
/// The recovery key's placeholder (`RecoverAccountPage.tsx`).
pub const RECOVERY_KEY_PLACEHOLDER: &str = "XXXX-XXXX-XXXX-XXXX-XXXX-XXXX-XXXX-XXXX";
/// `NEW_PASSWORD_DESCRIPTOR` (`CommonMessageDescriptors.ts:871-874`).
pub const NEW_PASSWORD: &str = msg!("New password");
/// `CONFIRM_NEW_PASSWORD_DESCRIPTOR` (`CommonMessageDescriptors.ts:875-878`).
pub const CONFIRM_NEW_PASSWORD: &str = msg!("Confirm new password");
/// The kit page's own `PASSWORDS_DO_NOT_MATCH_DESCRIPTOR` (`RecoverAccountPage.tsx`).
pub const KIT_PASSWORDS_DO_NOT_MATCH: &str = msg!("Passwords do not match");
/// `PASSWORDS_DO_NOT_MATCH_DESCRIPTOR` (`CommonMessageDescriptors.ts:879-882`), the reset
/// page's.
pub const PASSWORDS_DO_NOT_MATCH: &str = msg!("The passwords don't match.");
/// The submit of both forms (`RecoverAccountPage.tsx`, `ResetPasswordPage.tsx`).
pub const RESET_PASSWORD: &str = msg!("Reset password");
/// `RecoverAccountPage.tsx`, `.hint` (`no-kit-hint`).
pub const NO_KIT_HINT: &str =
    msg!("No recovery kit? Ask an admin of this instance for a password reset link.");
/// The way to the link's page from the kit's (new string: the web app opens the link
/// itself, this client has the link pasted).
pub const HAVE_RESET_LINK: &str = msg!("I have a reset link from an admin");
/// The link's page's title: `RESET_PASSWORD_DESCRIPTOR` (`ResetPasswordPage.tsx`, the page's
/// document title).
pub const RESET_TITLE: &str = msg!("Reset password");
/// The link's page on an instance that sends no email (new string).
pub const PASTE_LINK: &str =
    msg!("Paste the password reset link an admin of this instance gave you.");
/// The link's page on an instance that sends email (new string).
pub const PASTE_EMAILED_LINK: &str =
    msg!("If you already have a reset link, from the email or from an admin, paste it here.");
/// The email page's description (`ForgotPasswordForm.tsx`, `description--2`).
pub const EMAIL_DESCRIPTION: &str =
    msg!("Enter your email address and we'll send you a link to reset your password.");
/// `EMAIL_DESCRIPTOR` (`CommonMessageDescriptors.ts`): the email page's field.
pub const EMAIL: &str = msg!("Email");
/// The email page's submit (`ForgotPasswordForm.tsx`).
pub const SEND_RESET_LINK: &str = msg!("Send reset link");
/// `CHECK_YOUR_EMAIL_DESCRIPTOR` (`ForgotPasswordForm.tsx`): the title once sent.
pub const CHECK_YOUR_EMAIL: &str = msg!("Check your email");
/// `ForgotPasswordForm.tsx`, `.description` once sent.
pub const EMAIL_SENT: &str = msg!(
    "If an account uses that address, we've sent it password reset \
     instructions. Check your inbox for the reset link."
);
/// `ForgotPasswordPage.tsx`, the `sentFooter` link.
pub const RETURN_TO_SIGN_IN: &str = msg!("Return to sign-in");
/// `FORGOT_PASSWORD_SEND_FAILED_DESCRIPTOR` (`useForgotPasswordForm.ts`): any failure of the
/// request, under the field.
pub const SEND_FAILED: &str = msg!("Failed to send reset link. Try again.");
/// `ForgotPasswordPage.tsx`, the `formFooter`'s "Don't have an account?" and
/// `REGISTER_DESCRIPTOR`.
pub const NO_ACCOUNT: &str = msg!("Don't have an account?");
pub const REGISTER: &str = msg!("Register");
/// The way from the email page to the link's (new string: the web app opens the emailed
/// link itself).
pub const HAVE_EMAILED_LINK: &str = msg!("I have a reset link");
/// `ResetPasswordPage.tsx`, under an expired link on an email instance, and this client's
/// way from the link's page back to the email page.
pub const REQUEST_NEW_LINK: &str = msg!("Request a new reset link");
/// The link's field (new string).
pub const RESET_LINK: &str = msg!("Reset link");
/// The link's submit (new string).
pub const CONTINUE: &str = msg!("Continue");
/// A pasted text that is not a reset link (new string).
pub const NOT_A_RESET_LINK: &str = msg!("This isn't a password reset link. Paste the whole link.");
/// A reset link for another instance (new string); `{host}` is its host.
pub const OTHER_INSTANCE: &str = msg!(
    "This reset link is for another instance ({host}). Open it on that instance's sign-in screen."
);
/// `ResetPasswordPage.tsx`, the title while checking and of the form.
pub const SET_NEW_PASSWORD: &str = msg!("Set new password");
/// `ResetPasswordPage.tsx`, `.statusMessage`.
pub const VERIFYING: &str = msg!("Verifying your reset link…");
/// `ResetPasswordPage.tsx`, `.description--2`.
pub const SET_YOUR_NEW_PASSWORD: &str = msg!("Set your new password.");
/// `ResetPasswordPage.tsx`, `.title--2`.
pub const INVALID_TITLE: &str = msg!("Reset link invalid or expired");
/// `ResetPasswordPage.tsx`, `description--username`.
pub const INVALID_USERNAME: &str = msg!(
    "This reset link has expired or was already used. Ask an \
     admin for a new one, or use your recovery kit."
);
/// `ResetPasswordPage.tsx`, `.description` (email instances).
pub const INVALID_EMAIL: &str =
    msg!("This reset link has expired. Reset links last 1 hour. Please request a new one.");
/// `ResetPasswordPage.tsx`, `link--recover`.
pub const USE_RECOVERY_KIT: &str = msg!("Use your recovery kit");
/// The line under every recovery page's title: the instance the password goes to (new
/// string, review of #1468, S2; the login form's "Instance" label).
pub const INSTANCE_LINE: &str = msg!("Instance: {host}");
/// What the client waits for while a new password is on its way (new string, as the
/// registration's "Creating the account…").
pub const RESETTING: &str = msg!("Resetting your password…");

/// The recovery key's text size.
const KEY_SIZE: f32 = 13.0;
/// `.title`: 20 px semibold (`RecoverAccountPage.module.css`).
const TITLE_SIZE: f32 = 20.0;

/// What the recovery shows, computed from the store.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ForgotModel {
    /// The instance the page sends to, as its host (with the port when the URL names one):
    /// every page names it (review of #1468, S2).
    pub host: String,
    /// The page, or `None` when the new key shows.
    pub page: Option<Page>,
    /// The reset link's step.
    pub link_step: LinkStep,
    /// People sign in with a username here: the kit's page exists.
    pub username_sign_in: bool,
    /// The instance sends email.
    pub emails_enabled: bool,
    /// The email page's request was taken: "Check your email" (#1461).
    pub email_sent: bool,
    /// The new key shows (its card: [`kit_view`]).
    pub new_kit: Option<NewKitModel>,
    /// Above the form: a rate limit, the captcha, the network, the server's error, or its
    /// error for a field the page does not show.
    pub form_error: Option<String>,
    /// The server's errors by field (`login`, `recovery_key`, `password`).
    pub field_errors: Vec<(String, String)>,
    /// Under the link's field: why the pasted text was refused.
    pub link_error: Option<String>,
    /// A request is on its way: the fields and buttons are disabled.
    pub busy: bool,
    /// What the client waits for while `busy` (source text: the view translates it).
    pub status_text: Option<&'static str>,
}

/// The new key's card: the key (drawn by [`kit_view`] only; `Debug` hides it) and the tick.
#[derive(Clone)]
pub struct NewKitModel {
    key: SecretString,
    pub saved: bool,
}

impl PartialEq for NewKitModel {
    fn eq(&self, other: &Self) -> bool {
        self.saved == other.saved && self.key.expose_secret() == other.key.expose_secret()
    }
}

impl Eq for NewKitModel {}

impl fmt::Debug for NewKitModel {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("NewKitModel")
            .field("saved", &self.saved)
            .finish_non_exhaustive()
    }
}

impl ForgotModel {
    fn field_error(&self, path: &str) -> Option<String> {
        self.field_errors
            .iter()
            .find(|(field, _)| field == path)
            .map(|(_, message)| message.clone())
    }
}

/// The fields a page shows, for the server's errors.
fn shown_fields(page: Page) -> &'static [&'static str] {
    match page {
        Page::Kit => &["login", "recovery_key", "password"],
        Page::Link => &["password"],
        Page::Email => &["email"],
    }
}

/// Computes the recovery's model from the store.
#[must_use]
pub fn model(app: &App) -> ForgotModel {
    let session = &app.session;
    let recovery = &session.recovery;
    let page = recovery.page_on(session.username_sign_in, session.emails_enabled);
    let new_kit = recovery.new_kit.as_ref().map(|kit| NewKitModel {
        key: kit.key().clone(),
        saved: kit.saved,
    });
    let mut form_error = match &recovery.error {
        Some(RegistrationError::RateLimited(after)) => Some(rate_limited(*after)),
        Some(RegistrationError::CaptchaRequired) => Some(t(CAPTCHA_MESSAGE).to_owned()),
        Some(RegistrationError::Network(detail)) => Some(tf!(UNREACHABLE, detail = detail)),
        Some(RegistrationError::Refused(message)) => Some(message.clone()),
        None => None,
    };
    let mut field_errors = Vec::new();
    let mut elsewhere = Vec::new();
    for field in &recovery.field_errors {
        if page.is_some_and(|page| shown_fields(page).contains(&field.path.as_str())) {
            field_errors.push((field.path.clone(), field.message.clone()));
        } else {
            elsewhere.push(field.message.clone());
        }
    }
    if form_error.is_none() && !elsewhere.is_empty() {
        form_error = Some(elsewhere.join(" "));
    }
    let link_error = recovery.link_error.as_ref().map(|error| match error {
        LinkError::NotAResetLink => t(NOT_A_RESET_LINK).to_owned(),
        LinkError::OtherInstance { host } => tf!(OTHER_INSTANCE, host = host),
    });
    let busy =
        session.request_in_flight() || matches!(session.auth, Auth::Discovering | Auth::Recovering);
    let status_text = match session.auth {
        Auth::Discovering => Some(CONTACTING),
        // The email page's button only spins, as the original's.
        Auth::Recovering if page == Some(Page::Email) => None,
        Auth::Recovering if recovery.link_step != LinkStep::Checking => Some(RESETTING),
        _ => None,
    };
    let instance = &session.instance;
    let host = match (instance.host_str(), instance.port()) {
        (Some(host), Some(port)) => format!("{host}:{port}"),
        (Some(host), None) => host.to_owned(),
        (None, _) => instance.as_str().to_owned(),
    };
    // `useForgotPasswordForm`: any failure of the request is one line under the field.
    if page == Some(Page::Email) && form_error.take().is_some() && field_errors.is_empty() {
        field_errors.push(("email".to_owned(), t(SEND_FAILED).to_owned()));
    }
    ForgotModel {
        host,
        email_sent: recovery.email_sent,
        page: if new_kit.is_some() { None } else { page },
        link_step: recovery.link_step,
        username_sign_in: session.username_sign_in,
        emails_enabled: session.emails_enabled,
        new_kit,
        form_error,
        field_errors,
        link_error,
        busy,
        status_text,
    }
}

/// What has been typed into the recovery's pages. View-local; every field is a secret but
/// the username.
#[derive(Clone)]
pub struct ForgotForm {
    login: String,
    /// The email page's address.
    email: String,
    recovery_key: SecretString,
    password: SecretString,
    confirm: SecretString,
    link: SecretString,
    /// The last submit's own check, cleared by an edit of either password.
    problem: Option<PasswordProblem>,
}

impl Default for ForgotForm {
    fn default() -> Self {
        let empty = || SecretString::from(String::new());
        Self {
            login: String::new(),
            email: String::new(),
            recovery_key: empty(),
            password: empty(),
            confirm: empty(),
            link: empty(),
            problem: None,
        }
    }
}

impl fmt::Debug for ForgotForm {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("ForgotForm")
            .field("login", &self.login)
            .field("email", &self.email.len())
            .field("recovery_key", &"[redacted]")
            .field("password", &"[redacted]")
            .field("confirm", &"[redacted]")
            .field("link", &"[redacted]")
            .field("problem", &self.problem)
            .finish()
    }
}

impl ForgotForm {
    /// Forgets everything typed.
    pub fn clear(&mut self) {
        *self = Self::default();
    }

    /// Forgets the passwords.
    fn clear_passwords(&mut self) {
        self.password = SecretString::from(String::new());
        self.confirm = SecretString::from(String::new());
        self.problem = None;
    }

    /// Whether nothing secret is held (for tests: after leaving the page).
    #[must_use]
    pub fn holds_no_secret(&self) -> bool {
        self.recovery_key.expose_secret().is_empty()
            && self.password.expose_secret().is_empty()
            && self.confirm.expose_secret().is_empty()
            && self.link.expose_secret().is_empty()
    }

    /// The username typed.
    #[must_use]
    pub fn login(&self) -> &str {
        &self.login
    }

    /// The password check's message, in the page's words.
    fn problem_text(&self, page: Page) -> Option<(&'static str, &'static str)> {
        self.problem.map(|problem| match problem {
            PasswordProblem::Length => ("password", PASSWORD_LENGTH),
            PasswordProblem::Mismatch if page == Page::Kit => {
                ("confirm", KIT_PASSWORDS_DO_NOT_MATCH)
            }
            PasswordProblem::Mismatch => ("confirm", PASSWORDS_DO_NOT_MATCH),
        })
    }

    fn passwords_typed(&self) -> bool {
        !self.password.expose_secret().is_empty() && !self.confirm.expose_secret().is_empty()
    }

    /// Whether the page's submit may be pressed.
    fn can_submit(&self, model: &ForgotModel) -> bool {
        if model.busy {
            return false;
        }
        match model.page {
            Some(Page::Kit) => {
                !self.login.trim().is_empty()
                    && !self.recovery_key.expose_secret().trim().is_empty()
                    && self.passwords_typed()
            }
            Some(Page::Email) => !model.email_sent && !self.email.trim().is_empty(),
            Some(Page::Link) => match model.link_step {
                LinkStep::Entry | LinkStep::Invalid => !self.link.expose_secret().trim().is_empty(),
                LinkStep::Valid => self.passwords_typed(),
                LinkStep::Checking => false,
            },
            None => false,
        }
    }
}

/// A message of the recovery's pages.
#[derive(Clone, PartialEq, Eq)]
pub enum Message {
    LoginChanged(String),
    KeyChanged(String),
    /// A paste into the key's field: formatted as the original's `onPaste`.
    KeyPasted(String),
    PasswordChanged(String),
    ConfirmChanged(String),
    LinkChanged(String),
    /// The email page's field (#1461).
    EmailChanged(String),
    /// The email page's "Register": the registration form instead.
    Register,
    /// The page's submit, or Enter in a field.
    Submit,
    /// "I have a reset link from an admin".
    UseLink,
    /// "Use your recovery kit".
    UseKit,
    /// "Back to sign-in".
    Back,
    /// The new key's tick.
    SetSaved(bool),
    /// The new key's "Copy": the screen puts the key on the clipboard ([`copy_text`]).
    CopyKey,
    /// The new key's "Done".
    Done,
}

impl fmt::Debug for Message {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::LoginChanged(text) => f.debug_tuple("LoginChanged").field(text).finish(),
            Self::KeyChanged(_) => f.write_str("KeyChanged([redacted])"),
            Self::KeyPasted(_) => f.write_str("KeyPasted([redacted])"),
            Self::PasswordChanged(_) => f.write_str("PasswordChanged([redacted])"),
            Self::ConfirmChanged(_) => f.write_str("ConfirmChanged([redacted])"),
            Self::LinkChanged(_) => f.write_str("LinkChanged([redacted])"),
            Self::EmailChanged(text) => write!(f, "EmailChanged(<{} bytes>)", text.len()),
            Self::Register => f.write_str("Register"),
            Self::Submit => f.write_str("Submit"),
            Self::UseLink => f.write_str("UseLink"),
            Self::UseKit => f.write_str("UseKit"),
            Self::Back => f.write_str("Back"),
            Self::SetSaved(saved) => f.debug_tuple("SetSaved").field(saved).finish(),
            Self::CopyKey => f.write_str("CopyKey"),
            Self::Done => f.write_str("Done"),
        }
    }
}

/// The text "Copy" puts on the clipboard: the new key, read on the press only (and cleared
/// from the clipboard after a while, #1469).
#[must_use]
pub fn copy_text(message: &Message, app: &App) -> Option<SecretString> {
    matches!(message, Message::CopyKey)
        .then(|| app.session.recovery.new_kit.as_ref())
        .flatten()
        .map(|kit| kit.key().clone())
}

/// Applies `message` to the form and returns what the store has to be told.
pub fn update(form: &mut Form, message: Message, app: &App) -> Vec<UserAction> {
    let forgot = &mut form.forgot;
    let action = match message {
        Message::LoginChanged(text) => {
            forgot.login = text;
            return Vec::new();
        }
        Message::KeyChanged(text) => {
            forgot.recovery_key = SecretString::from(text);
            return Vec::new();
        }
        Message::KeyPasted(text) => {
            forgot.recovery_key = SecretString::from(recovery::format_recovery_key_input(&text));
            return Vec::new();
        }
        Message::PasswordChanged(text) => {
            forgot.password = SecretString::from(text);
            forgot.problem = None;
            return Vec::new();
        }
        Message::ConfirmChanged(text) => {
            forgot.confirm = SecretString::from(text);
            forgot.problem = None;
            return Vec::new();
        }
        Message::LinkChanged(text) => {
            forgot.link = SecretString::from(text);
            return Vec::new();
        }
        Message::EmailChanged(text) => {
            forgot.email = text;
            return Vec::new();
        }
        Message::Register => {
            forgot.clear();
            return vec![
                UserAction::Recovery(RecoveryAction::Close),
                UserAction::OpenRegistration,
            ];
        }
        Message::Submit => return submit(forgot, app),
        Message::UseLink => {
            forgot.clear_passwords();
            RecoveryAction::UseLink
        }
        Message::UseKit => {
            forgot.clear_passwords();
            forgot.link = SecretString::from(String::new());
            RecoveryAction::UseKit
        }
        Message::Back => {
            forgot.clear();
            RecoveryAction::Close
        }
        Message::SetSaved(saved) => RecoveryAction::SetKitSaved(saved),
        Message::CopyKey => return Vec::new(),
        Message::Done => RecoveryAction::Done,
    };
    vec![UserAction::Recovery(action)]
}

fn submit(forgot: &mut ForgotForm, app: &App) -> Vec<UserAction> {
    let model = model(app);
    if !forgot.can_submit(&model) {
        return Vec::new();
    }
    let page = model.page;
    let check = |forgot: &mut ForgotForm| {
        let checked = recovery::check_new_password(
            forgot.password.expose_secret(),
            forgot.confirm.expose_secret(),
        );
        forgot.problem = checked.err();
        checked.is_ok()
    };
    let action = match (page, model.link_step) {
        (Some(Page::Kit), _) => {
            if !check(forgot) {
                return Vec::new();
            }
            let key = recovery::format_recovery_key_input(forgot.recovery_key.expose_secret());
            forgot.recovery_key = SecretString::from(key.clone());
            RecoveryAction::SubmitKit(Box::new(KitForm {
                login: forgot.login.trim().to_owned(),
                recovery_key: SecretString::from(key),
                password: forgot.password.clone(),
            }))
        }
        (Some(Page::Email), _) => {
            RecoveryAction::RequestEmail(fluxer_proto::ForgotPasswordRequest {
                email: forgot.email.trim().to_owned(),
            })
        }
        (Some(Page::Link), LinkStep::Entry | LinkStep::Invalid) => {
            let link = std::mem::replace(&mut forgot.link, SecretString::from(String::new()));
            RecoveryAction::CheckLink {
                link,
                others: Vec::new(),
            }
        }
        (Some(Page::Link), LinkStep::Valid) => {
            if !check(forgot) {
                return Vec::new();
            }
            RecoveryAction::SubmitReset {
                password: forgot.password.clone(),
            }
        }
        (Some(Page::Link), LinkStep::Checking) | (None, _) => return Vec::new(),
    };
    vec![UserAction::Recovery(action)]
}

/// Draws the page shown: the card's content.
pub fn view<'a>(model: &ForgotModel, form: &Form) -> Element<'a, LoginMessage> {
    let forgot = &form.forgot;
    match model.page {
        Some(Page::Kit) => kit_page(model, forgot),
        Some(Page::Link) => link_page(model, forgot),
        Some(Page::Email) => email_page(model, forgot),
        // The new key is drawn by `kit_view`, as a card of its own.
        None => column![].into(),
    }
}

fn message(make: fn(String) -> Message) -> impl Fn(String) -> LoginMessage {
    move |text| LoginMessage::Forgot(make(text))
}

fn kit_page<'a>(model: &ForgotModel, forgot: &ForgotForm) -> Element<'a, LoginMessage> {
    let editable = !model.busy;
    let submit = forgot
        .can_submit(model)
        .then_some(LoginMessage::Forgot(Message::Submit));
    let problem = forgot.problem_text(Page::Kit);
    let login = text_input::input("", &forgot.login)
        .id(FIRST_INPUT)
        .on_input_maybe(editable.then(|| message(Message::LoginChanged)))
        .on_submit_maybe(submit.clone());
    let key = text_input::input(
        RECOVERY_KEY_PLACEHOLDER,
        forgot.recovery_key.expose_secret(),
    )
    // `.keyInput`, monospace; 13 px so the 39 characters fit the card (the original
    // shrinks it to 0.75rem on narrow screens).
    .font(FONT_MONO)
    .size(KEY_SIZE)
    .on_input_maybe(editable.then(|| message(Message::KeyChanged)))
    .on_paste_maybe(editable.then(|| message(Message::KeyPasted)))
    .on_submit_maybe(submit.clone());
    let fields = column![
        text_input::field(t(USERNAME), login, model.field_error("login")),
        text_input::field(t(RECOVERY_KEY), key, model.field_error("recovery_key")),
        password_fields(model, forgot, problem, submit.clone(), false),
    ]
    .spacing(24);
    let mut page = header(
        model,
        RECOVER_TITLE,
        Some(t(RECOVER_DESCRIPTION).to_owned()),
    );
    page = page.push(model.form_error.clone().map(error_box));
    page = page
        .push(column![fields, submit_button(model, submit)].spacing(24))
        .push(space().height(24))
        .push(
            column![
                centred(
                    text(t(NO_KIT_HINT))
                        .size(14.0)
                        .line_height(Pixels(20.0))
                        .style(palette::text::muted),
                ),
                space().height(16),
                centred_link(HAVE_RESET_LINK, Message::UseLink, editable),
                space().height(8),
                centred_link(BACK_TO_SIGN_IN, Message::Back, true),
            ]
            .width(Fill),
        );
    page.into()
}

fn link_page<'a>(model: &ForgotModel, forgot: &ForgotForm) -> Element<'a, LoginMessage> {
    let editable = !model.busy;
    let submit = forgot
        .can_submit(model)
        .then_some(LoginMessage::Forgot(Message::Submit));
    // The other way: the recovery kit on a username instance, a new email on an email one.
    let recover_link = if model.username_sign_in {
        Some(centred_link(USE_RECOVERY_KIT, Message::UseKit, editable))
    } else if model.emails_enabled {
        Some(centred_link(REQUEST_NEW_LINK, Message::UseKit, editable))
    } else {
        None
    };
    let back = centred_link(BACK_TO_SIGN_IN, Message::Back, true);
    match model.link_step {
        LinkStep::Entry => {
            let description = if model.emails_enabled {
                t(PASTE_EMAILED_LINK).to_owned()
            } else {
                t(PASTE_LINK).to_owned()
            };
            let link = text_input::input("https://", forgot.link.expose_secret())
                .id(FIRST_INPUT)
                .on_input_maybe(editable.then(|| message(Message::LinkChanged)))
                .on_submit_maybe(submit.clone());
            header(model, RESET_TITLE, Some(description))
                .push(model.form_error.clone().map(error_box))
                .push(
                    column![
                        text_input::field(t(RESET_LINK), link, model.link_error.clone()),
                        submit_button_labelled(model, CONTINUE, submit),
                    ]
                    .spacing(24),
                )
                .push(space().height(24))
                .push(footer_links(recover_link, back))
                .into()
        }
        LinkStep::Checking => header(model, SET_NEW_PASSWORD, None)
            .push(centred(
                text(t(VERIFYING))
                    .size(14.0)
                    .line_height(Pixels(20.0))
                    .style(palette::text::muted),
            ))
            .into(),
        LinkStep::Invalid => {
            let description = if model.username_sign_in {
                INVALID_USERNAME
            } else {
                INVALID_EMAIL
            };
            header(model, INVALID_TITLE, Some(t(description).to_owned()))
                .push(footer_links(recover_link, back))
                .into()
        }
        LinkStep::Valid => {
            let problem = forgot.problem_text(Page::Link);
            header(
                model,
                SET_NEW_PASSWORD,
                Some(t(SET_YOUR_NEW_PASSWORD).to_owned()),
            )
            .push(model.form_error.clone().map(error_box))
            .push(
                column![
                    password_fields(model, forgot, problem, submit.clone(), true),
                    submit_button(model, submit),
                ]
                .spacing(24),
            )
            .push(space().height(24))
            .push(footer_links(None, back))
            .into()
        }
    }
}

/// The email page (#1461; `ForgotPasswordForm.tsx`, `ForgotPasswordPage.tsx`): "Forgot your
/// password?", the line, Email and "Send reset link", then "I have a reset link", "Back to
/// sign-in" and "Don't have an account? Register"; once sent, "Check your email", its line,
/// "I have a reset link" and "Return to sign-in".
fn email_page<'a>(model: &ForgotModel, forgot: &ForgotForm) -> Element<'a, LoginMessage> {
    let editable = !model.busy;
    let have_link = centred_link(HAVE_EMAILED_LINK, Message::UseLink, editable);
    if model.email_sent {
        return header(model, CHECK_YOUR_EMAIL, Some(t(EMAIL_SENT).to_owned()))
            .push(footer_links(
                Some(have_link),
                centred_link(RETURN_TO_SIGN_IN, Message::Back, true),
            ))
            .into();
    }
    let submit = forgot
        .can_submit(model)
        .then_some(LoginMessage::Forgot(Message::Submit));
    let email = text_input::input("", &forgot.email)
        .id(FIRST_INPUT)
        .on_input_maybe(editable.then(|| message(Message::EmailChanged)))
        .on_submit_maybe(submit.clone());
    let register = container(
        iced::widget::row![
            text(t(NO_ACCOUNT))
                .size(14.0)
                .line_height(Pixels(20.0))
                .style(palette::text::muted),
            button::link(t(REGISTER))
                .on_press_maybe(editable.then_some(LoginMessage::Forgot(Message::Register))),
        ]
        .spacing(4)
        .align_y(Center),
    )
    .center_x(Fill);
    header(
        model,
        FORGOT_YOUR_PASSWORD,
        Some(t(EMAIL_DESCRIPTION).to_owned()),
    )
    .push(model.form_error.clone().map(error_box))
    .push(
        column![
            text_input::field(t(EMAIL), email, model.field_error("email")),
            submit_button_labelled(model, SEND_RESET_LINK, submit),
        ]
        .spacing(24),
    )
    .push(space().height(24))
    .push(footer_links(Some(have_link), back_link()))
    .push(space().height(8))
    .push(register)
    .into()
}

fn back_link<'a>() -> Element<'a, LoginMessage> {
    centred_link(BACK_TO_SIGN_IN, Message::Back, true)
}

/// New password and Confirm new password, with the check's message or the server's.
fn password_fields<'a>(
    model: &ForgotModel,
    forgot: &ForgotForm,
    problem: Option<(&'static str, &'static str)>,
    submit: Option<LoginMessage>,
    first: bool,
) -> Element<'a, LoginMessage> {
    let editable = !model.busy;
    let mut password = text_input::input("", forgot.password.expose_secret())
        .secure(true)
        .on_input_maybe(editable.then(|| message(Message::PasswordChanged)))
        .on_submit_maybe(submit.clone());
    if first {
        password = password.id(FIRST_INPUT);
    }
    let confirm = text_input::input("", forgot.confirm.expose_secret())
        .secure(true)
        .on_input_maybe(editable.then(|| message(Message::ConfirmChanged)))
        .on_submit_maybe(submit);
    let error_of = |field: &str| {
        problem
            .filter(|(path, _)| *path == field)
            .map(|(_, text)| t(text).to_owned())
    };
    column![
        text_input::field(
            t(NEW_PASSWORD),
            password,
            error_of("password").or_else(|| model.field_error("password")),
        ),
        text_input::field(t(CONFIRM_NEW_PASSWORD), confirm, error_of("confirm")),
    ]
    .spacing(24)
    .into()
}

/// `.title` and `.description` (`RecoverAccountPage.module.css`): centred, 20 px semibold,
/// then the instance the page sends to ([`INSTANCE_LINE`]), then 14 px `--text-tertiary`
/// with 2 rem below. `label` is source text; `description` is already translated.
fn header<'a>(
    model: &ForgotModel,
    label: &'static str,
    description: Option<String>,
) -> Column<'a, LoginMessage, Theme> {
    column![
        title(label, TITLE_SIZE),
        space().height(4),
        centred(
            text(tf!(INSTANCE_LINE, host = model.host))
                .size(14.0)
                .line_height(Pixels(20.0))
                .style(palette::text::secondary),
        ),
        space().height(8),
    ]
    .push(description.map(|description| {
        column![
            centred(
                text(description)
                    .size(14.0)
                    .line_height(Pixels(22.75))
                    .style(palette::text::muted),
            ),
            space().height(32),
        ]
    }))
    .width(Fill)
}

/// `<Button type="submit" fitContainer>`, with what the client waits for above it.
fn submit_button<'a>(
    model: &ForgotModel,
    submit: Option<LoginMessage>,
) -> Element<'a, LoginMessage> {
    submit_button_labelled(model, RESET_PASSWORD, submit)
}

/// `label` and the status are source text, drawn translated.
fn submit_button_labelled<'a>(
    model: &ForgotModel,
    label: &'static str,
    submit: Option<LoginMessage>,
) -> Element<'a, LoginMessage> {
    column![]
        .push(model.status_text.map(|status| {
            text(t(status))
                .size(14.0)
                .line_height(Pixels(20.0))
                .style(palette::text::secondary)
        }))
        .push(button::primary(t(label)).width(Fill).on_press_maybe(submit))
        .spacing(8)
        .into()
}

/// `.footer`: the page's links, centred, 1.5 rem below the form.
fn footer_links<'a>(
    first: Option<Element<'a, LoginMessage>>,
    back: Element<'a, LoginMessage>,
) -> Element<'a, LoginMessage> {
    column![]
        .push(first.map(|link| column![link, space().height(8)]))
        .push(back)
        .width(Fill)
        .into()
}

/// `.link` (`RecoverAccountPage.module.css`): 14 px `--text-tertiary`, `--text-primary` when
/// hovered, centred; `label` is source text, drawn translated.
fn centred_link<'a>(
    label: &'static str,
    on_press: Message,
    enabled: bool,
) -> Element<'a, LoginMessage> {
    container(
        button::link(t(label)).on_press_maybe(enabled.then_some(LoginMessage::Forgot(on_press))),
    )
    .center_x(Fill)
    .into()
}

/// `.formError`: the error above the form, in a danger border (`RecoverAccountPage.module.css`).
fn error_box<'a>(error: String) -> Element<'a, LoginMessage> {
    column![
        container(centred(
            text(error)
                .size(14.0)
                .line_height(Pixels(19.6))
                .style(palette::text::danger),
        ),)
        .width(Fill)
        .padding([12, 16])
        .style(|theme: &Theme| {
            let colors = theme.colors();
            container::Style {
                background: Some(colors.status_danger.scale_alpha(0.12).into()),
                border: Border {
                    color: colors.status_danger,
                    width: 1.0,
                    radius: 8.0.into(),
                },
                ..container::Style::default()
            }
        }),
        space().height(16),
    ]
    .into()
}

/// The new key's card: "Your recovery kit" with the recovered text (`RecoveryKitModal.tsx`,
/// reason `recovered`), as the Account page's modal draws it.
pub fn kit_view<'a>(model: &ForgotModel) -> Option<Element<'a, LoginMessage>> {
    let kit = model.new_kit.as_ref()?;
    Some(recovery_kit_modal::card(
        &kit.key,
        kit.saved,
        recovery_kit_modal::RECOVERED_DESCRIPTION,
        KitMessages {
            copy: LoginMessage::Forgot(Message::CopyKey),
            set_saved: |saved| LoginMessage::Forgot(Message::SetSaved(saved)),
            done: LoginMessage::Forgot(Message::Done),
        },
    ))
}

/// The card's width ([`modal::SMALL`]).
pub const KIT_WIDTH: f32 = modal::SMALL;
