//! "Forgot your password?" (#1350): what the login screen's recovery forms send, what the
//! session keeps about them, and the strict reading of a pasted password reset link.
//!
//! An instance where people sign in with a username sends no email, so it offers two ways
//! back into an account (`fork:fluxer_api/src/api/auth/AuthController.ts`):
//!
//! - **the recovery kit**: `POST /auth/recover` with the username, the recovery key and a new
//!   password (`AuthRecoveryKit.ts` `recoverAccount`). It ends every session, replaces the
//!   kit and answers the new key, with a session or, for an account with two-factor
//!   authentication, a second-factor ticket (the password and the key then change once the
//!   code is accepted, `applyPendingRecovery`);
//! - **an admin's reset link** (`AdminUserSecurityService.ts` `createPasswordResetLink`:
//!   `{app base URL}/reset#token={64 letters and digits}`, one use, one hour):
//!   `GET /auth/reset/{token}` checks it, `POST /auth/reset` sets the password, ends every
//!   session and answers as a login does (`AuthPassword.ts` `resetPassword`).
//!
//! The flow is part of the session ([`crate::Session`], [`crate::Auth::Recovering`]):
//!
//! ```text
//! LoggedOut --Open--> (Discovering, when the instance is not known yet) --> LoggedOut
//!     |                 the page is the kit's (username instances) or the link's
//!     +--SubmitKit--> Recovering --session--> LoggedOut + the new key --Done--> LoggedIn
//!     |                   |--ticket--> AwaitingTotp --code ok--> LoggedOut + the new key
//!     |                   +--refusal / failure--> LoggedOut + errors
//!     +--CheckLink--> Recovering (--web app confirmed-->) --valid--> LoggedOut, the password form --SubmitReset-->
//!                         |                   Recovering --session--> LoggedIn
//!                         |                               |--ticket--> AwaitingTotp
//!                         +--invalid--> LoggedOut, "Reset link invalid or expired"
//! ```
//!
//! No secret is logged or shown by `Debug`: the key, the password, the link and its token are
//! [`SecretString`]s, held only while their step needs them, and dropped when the flow closes.
//! Nothing here reveals whether a username exists: the server answers a wrong key and an
//! unknown username alike, and the client shows that answer.

use std::fmt;

use fluxer_proto::Timestamp;
use fluxer_proto::models::{PASSWORD_MAX, PASSWORD_MIN};
use secrecy::{ExposeSecret, SecretString};
use url::Url;

use crate::registration::{FieldError, RegistrationError};

/// The length of a reset token (`ResetPasswordTokenParam`: 64 characters).
pub const RESET_TOKEN_LENGTH: usize = 64;
/// The longest link read, in bytes (the deep links' limit, `shell::links::MAX_LINK_BYTES`).
pub const MAX_LINK_BYTES: usize = 2048;
/// The length of a recovery key without its dashes (`RECOVERY_KEY_LENGTH`,
/// `fork:packages/constants/src/RecoveryKeyUtils.ts`).
pub const RECOVERY_KEY_LENGTH: usize = 32;
/// `RECOVERY_KEY_ALPHABET` (`RecoveryKeyUtils.ts`): Crockford's Base32.
const RECOVERY_KEY_ALPHABET: &str = "0123456789ABCDEFGHJKMNPQRSTVWXYZ";

/// What "I have my recovery key" sends (`RecoverAccountPage.tsx` `onSubmit`). `Debug`
/// shows the username only.
#[derive(Clone)]
pub struct KitForm {
    /// The username, trimmed (`values.login.trim()`).
    pub login: String,
    pub recovery_key: SecretString,
    pub password: SecretString,
}

impl fmt::Debug for KitForm {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("KitForm")
            .field("login", &self.login)
            .field("recovery_key", &"<redacted>")
            .field("password", &"<redacted>")
            .finish()
    }
}

impl KitForm {
    /// The request body.
    #[must_use]
    pub fn request(&self) -> fluxer_proto::RecoverAccountRequest {
        fluxer_proto::RecoverAccountRequest {
            login: self.login.clone(),
            recovery_key: self.recovery_key.expose_secret().to_owned(),
            password: self.password.expose_secret().to_owned(),
        }
    }
}

/// The token of a reset link, once [`parse_reset_link`] has read it. `Debug` hides it.
#[derive(Clone)]
pub struct ResetToken(SecretString);

impl ResetToken {
    /// The token, for the one request that sends it.
    #[must_use]
    pub fn expose(&self) -> &str {
        self.0.expose_secret()
    }
}

impl fmt::Debug for ResetToken {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str("ResetToken(<redacted>)")
    }
}

/// Why a pasted text is not a reset link this screen can use. The UI owns the wording.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum LinkError {
    /// Not a password reset link as the server makes them: not an `http(s)` URL, a user name
    /// or password in it, a query, another path, no token or a token of another shape.
    NotAResetLink,
    /// A reset link for another instance than the screen's (by whole origin: scheme, host
    /// and port). It is never sent anywhere. `host` names it for the message.
    OtherInstance { host: String },
}

/// Reads `text` as a password reset link of the instance `instance` (whose web app is at
/// `webapp`, from its discovery document) and returns its token. The link must be what
/// `createPasswordResetLink` makes: `http` or `https`, no user name, password or query, the
/// path `/reset` (or the web app's path then `/reset`), the fragment exactly
/// `token=<64 letters and digits>`, and the origin the instance's or its web app's. Anything
/// else is refused before any request; only the token is ever sent, to `instance`.
///
/// A link on the instance's own origin is the instance's. A link on another origin that only
/// the instance's discovery document names as its web app is not trusted on that word alone
/// (an instance's discovery could name another instance, review of #1468, M2):
/// [`ParsedLink::confirm`] then names the origin the session must confirm first.
///
/// # Errors
///
/// [`LinkError`] says why the text cannot be used.
pub fn parse_reset_link(
    text: &str,
    instance: &Url,
    webapp: Option<&str>,
) -> Result<ParsedLink, LinkError> {
    let text = text.trim();
    if text.is_empty() || text.len() > MAX_LINK_BYTES {
        return Err(LinkError::NotAResetLink);
    }
    let url = Url::parse(text).map_err(|_| LinkError::NotAResetLink)?;
    if !matches!(url.scheme(), "http" | "https")
        || !url.has_host()
        || !url.username().is_empty()
        || url.password().is_some()
        || url.query().is_some()
    {
        return Err(LinkError::NotAResetLink);
    }
    let token = url
        .fragment()
        .and_then(|fragment| fragment.strip_prefix("token="))
        .filter(|token| is_reset_token(token))
        .ok_or(LinkError::NotAResetLink)?;
    let webapp = webapp
        .and_then(|webapp| Url::parse(webapp).ok())
        .filter(|webapp| matches!(webapp.scheme(), "http" | "https"));
    let origin = url.origin();
    let on_instance = origin == instance.origin();
    let on_webapp = webapp
        .as_ref()
        .is_some_and(|webapp| origin == webapp.origin());
    let path_ok = url.path() == "/reset"
        || webapp.as_ref().is_some_and(|webapp| {
            on_webapp && url.path() == format!("{}/reset", webapp.path().trim_end_matches('/'))
        });
    if !path_ok {
        return Err(LinkError::NotAResetLink);
    }
    if !on_instance && !on_webapp {
        return Err(LinkError::OtherInstance {
            host: url.host_str().unwrap_or_default().to_owned(),
        });
    }
    Ok(ParsedLink {
        token: ResetToken(SecretString::from(token.to_owned())),
        confirm: (!on_instance)
            .then(|| Url::parse(&origin.ascii_serialization()).ok())
            .flatten(),
    })
}

/// A reset link [`parse_reset_link`] read.
#[derive(Debug)]
pub struct ParsedLink {
    pub token: ResetToken,
    /// The link's origin when it is not the instance's but only its discovered web app's:
    /// the session confirms it ([`crate::ApiRequest::ConfirmWebApp`]) before the token goes.
    pub confirm: Option<Url>,
}

/// Whether `token` has the shape of the server's reset tokens: [`RESET_TOKEN_LENGTH`] ASCII
/// letters and digits (`RandomUtils.randomString`).
#[must_use]
pub fn is_reset_token(token: &str) -> bool {
    token.len() == RESET_TOKEN_LENGTH && token.bytes().all(|byte| byte.is_ascii_alphanumeric())
}

/// Whether `url` has the shape of a reset link (`/reset` at the end of its path and a
/// `token=` fragment), whatever its instance. Such a link handed to the client from outside
/// (a second launch, the command line) is not opened: a reset link is only ever pasted on a
/// login screen, whose instance the person picked (review of #1468, M2).
#[must_use]
pub fn looks_like_reset_link(url: &Url) -> bool {
    matches!(url.scheme(), "http" | "https")
        && url.path().ends_with("/reset")
        && url
            .fragment()
            .is_some_and(|fragment| fragment.starts_with("token="))
}

/// `formatRecoveryKeyInput` (`RecoveryKeyUtils.ts`): the key as typed or pasted, with spaces
/// and dashes dropped, `O`, `I` and `L` read as `0`, `1` and `1`, other characters left out,
/// upper case, at most [`RECOVERY_KEY_LENGTH`] characters, in groups of four.
#[must_use]
pub fn format_recovery_key_input(input: &str) -> String {
    let mut normalized = String::with_capacity(RECOVERY_KEY_LENGTH);
    for character in input.chars() {
        if character.is_whitespace()
            || matches!(character, '-' | '\u{2010}'..='\u{2015}' | '\u{2212}')
        {
            continue;
        }
        let upper = character.to_ascii_uppercase();
        let mapped = match upper {
            'O' => '0',
            'I' | 'L' => '1',
            other => other,
        };
        if !RECOVERY_KEY_ALPHABET.contains(mapped) {
            continue;
        }
        normalized.push(mapped);
        if normalized.len() >= RECOVERY_KEY_LENGTH {
            break;
        }
    }
    let groups: Vec<&str> = normalized
        .as_bytes()
        .chunks(4)
        .map(|group| std::str::from_utf8(group).unwrap_or_default())
        .collect();
    groups.join("-")
}

/// Why the new password cannot be sent: the change-password modal's rule
/// ([`crate::settings::account::check_password`]: 8 to 256 characters, equal).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum PasswordProblem {
    Length,
    Mismatch,
}

/// The new password's check, before anything is sent.
///
/// # Errors
///
/// The first problem.
pub fn check_new_password(password: &str, confirm: &str) -> Result<(), PasswordProblem> {
    let length = password.chars().count();
    if !(PASSWORD_MIN..=PASSWORD_MAX).contains(&length) {
        return Err(PasswordProblem::Length);
    }
    if password != confirm {
        return Err(PasswordProblem::Mismatch);
    }
    Ok(())
}

/// Which form the recovery shows.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Page {
    /// "Recover your account": username, recovery key, new password (username instances).
    Kit,
    /// The reset link of an admin (or of an email): paste it, then the new password.
    Link,
    /// "Forgot your password?" on an instance that sends email (#1461): the address the
    /// reset link goes to, then "Check your email".
    Email,
}

/// Where the reset link's page stands.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum LinkStep {
    /// "Paste the link".
    #[default]
    Entry,
    /// `GET /auth/reset/{token}` is on its way: "Verifying your reset link…".
    Checking,
    /// The link is valid: "Set new password".
    Valid,
    /// "Reset link invalid or expired".
    Invalid,
}

/// The new recovery key, shown once with the "save it" tick before the account signs in
/// (`RecoveryKitModal.tsx`, reason `recovered`).
#[derive(Clone)]
pub struct NewKit {
    key: SecretString,
    pub created_at: Timestamp,
    /// "I've stored my recovery kit somewhere safe".
    pub saved: bool,
}

impl NewKit {
    /// The key, for the view to draw and for "Copy".
    #[must_use]
    pub fn key(&self) -> &SecretString {
        &self.key
    }
}

impl fmt::Debug for NewKit {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("NewKit")
            .field("saved", &self.saved)
            .finish_non_exhaustive()
    }
}

/// The recovery side of the session.
#[derive(Clone, Default)]
pub struct Recovery {
    /// "Forgot your password?" was pressed: the login screen shows a recovery page.
    pub open: bool,
    /// "I have a reset link from an admin" (or the instance has no recovery kits).
    pub(crate) link_chosen: bool,
    /// The reset link's page.
    pub link_step: LinkStep,
    /// Why the pasted text was refused before anything was sent.
    pub link_error: Option<LinkError>,
    /// The server's errors of the last attempt, by field.
    pub field_errors: Vec<FieldError>,
    /// Why the last attempt failed, when it was not about a field.
    pub error: Option<RegistrationError>,
    /// The new recovery key, shown until "Done".
    pub new_kit: Option<NewKit>,
    /// The email page's request was taken: "Check your email" (#1461).
    pub email_sent: bool,
    /// The reset link's token, from its check until the password is sent.
    pub(crate) token: Option<ResetToken>,
    /// The web app origin being confirmed before the link's token is sent
    /// ([`ParsedLink::confirm`]).
    pub(crate) confirming: Option<Url>,
    /// The session that signs in on "Done", while the new key shows, and the instance's
    /// endpoints it signs in with (kept with the card, so "Done" always works).
    pub(crate) signs_in: Option<fluxer_proto::AuthToken>,
    pub(crate) signs_in_endpoints: Option<fluxer_proto::Endpoints>,
    /// The new key of a recovery waiting for its second factor: shown once the code is
    /// accepted (it works only from then on).
    pub(crate) kit_after_code: Option<NewKit>,
    /// The second-factor step on screen finishes a recovery or a reset: its answer ends the
    /// account's other sessions on this client too.
    pub(crate) code_ends_sessions: bool,
}

impl fmt::Debug for Recovery {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("Recovery")
            .field("open", &self.open)
            .field("link_chosen", &self.link_chosen)
            .field("link_step", &self.link_step)
            .field("link_error", &self.link_error)
            .field("field_errors", &self.field_errors)
            .field("error", &self.error)
            .field("new_kit", &self.new_kit.is_some())
            .field("email_sent", &self.email_sent)
            .field("token", &self.token.is_some())
            .field("signs_in", &self.signs_in.is_some())
            .finish_non_exhaustive()
    }
}

impl Recovery {
    /// The page shown: the kit's on a username instance unless the link was chosen, else the
    /// link's. `None` while closed.
    #[must_use]
    pub fn page(&self, username_sign_in: bool) -> Option<Page> {
        if !self.open {
            None
        } else if username_sign_in && !self.link_chosen {
            Some(Page::Kit)
        } else {
            Some(Page::Link)
        }
    }

    /// The page shown on an instance that sends email or not: [`Page::Email`] in place of
    /// the link's page on an email instance, unless the link was chosen (#1461).
    #[must_use]
    pub fn page_on(&self, username_sign_in: bool, emails_enabled: bool) -> Option<Page> {
        match self.page(username_sign_in) {
            Some(Page::Link) if emails_enabled && !username_sign_in && !self.link_chosen => {
                Some(Page::Email)
            }
            page => page,
        }
    }

    /// The server's error for `path`, if it named that field.
    #[must_use]
    pub fn field_error(&self, path: &str) -> Option<&str> {
        self.field_errors
            .iter()
            .find(|field| field.path == path)
            .map(|field| field.message.as_str())
    }

    /// Forgets the outcome of the last attempt.
    pub(crate) fn clear_outcome(&mut self) {
        self.field_errors.clear();
        self.error = None;
        self.link_error = None;
    }

    /// Opens a page: the kit's (`false`) or the link's (`true`).
    pub(crate) fn choose_link(&mut self, link: bool) {
        self.link_chosen = link;
        self.link_step = LinkStep::Entry;
        self.email_sent = false;
        self.token = None;
        self.clear_outcome();
    }

    /// Shows the new key (`created_at` from the answer).
    pub(crate) fn new_kit(key: &str, created_at: Timestamp) -> NewKit {
        NewKit {
            key: SecretString::from(key.to_owned()),
            created_at,
            saved: false,
        }
    }
}

/// What the recovery pages do ([`crate::UserAction::Recovery`]). Only honoured while logged
/// out, on the account whose login screen sent them.
#[derive(Clone, Debug)]
pub enum RecoveryAction {
    /// "Forgot your password?": the recovery page of the instance (its discovery document
    /// first when it is not known).
    Open,
    /// "I have a reset link from an admin".
    UseLink,
    /// "Use your recovery kit", and on an email instance "Request a new reset link" (#1461):
    /// the page that is not the link's.
    UseKit,
    /// "Send reset link" on the email page (#1461): `POST /auth/forgot` with the address.
    RequestEmail(fluxer_proto::ForgotPasswordRequest),
    /// "Back to sign-in"; cancels a request on its way.
    Close,
    /// "Reset password" on the kit's page. Boxed: the form is larger than the other actions.
    SubmitKit(Box<KitForm>),
    /// "Continue" on the link's page: the pasted text, read by [`parse_reset_link`]. `others`
    /// is filled by the client (the UI sends it empty): the instance origins of every other
    /// account it holds, which a link that only the discovered web app vouches for may never
    /// be (review of #1468, M2).
    CheckLink {
        link: SecretString,
        others: Vec<url::Origin>,
    },
    /// "Reset password" once the link is valid.
    SubmitReset { password: SecretString },
    /// The new key's "I've stored my recovery kit somewhere safe".
    SetKitSaved(bool),
    /// The new key's "Done" (with the tick only): the account signs in.
    Done,
}
