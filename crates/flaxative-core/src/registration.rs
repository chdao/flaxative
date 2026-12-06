//! Account registration (#1349): what the registration form sends, what the session keeps
//! about it, and the form's own checks, cloned from the original's
//! `fork:fluxer_app/src/features/auth/flow/AuthRegisterFormCore.tsx` and `DateOfBirthRules.ts`.
//!
//! The flow itself is part of the session ([`crate::Session`], [`crate::Auth::Registering`]):
//!
//! ```text
//! LoggedOut --OpenRegistration--> (Discovering, when the instance is not known yet) --> LoggedOut
//!     |                                 the form now knows the instance's registration settings
//!     +--SubmitRegistration--> (Discovering -->) Registering --Register ok--> LoggedIn
//!                                                    |-- pending approval --> LoggedOut + notice
//!                                                    |-- field errors -----> LoggedOut + errors
//!                                                    +-- failure ----------> LoggedOut + error
//! ```

use std::fmt;
use std::time::Duration;

use fluxer_proto::errors::ApiFieldError;
use fluxer_proto::{RegisterRequest, RegistrationPolicy};
use secrecy::{ExposeSecret, SecretString};

use crate::error::CoreError;

/// Longest username the form accepts (`MAX_USERNAME_LENGTH`).
pub const MAX_USERNAME_LENGTH: usize = 32;
/// Oldest date of birth the form takes as real, in years (`MAXIMUM_PLAUSIBLE_AGE`,
/// `fork:packages/constants/src/RegionalMinimumAge.ts`).
pub const MAXIMUM_PLAUSIBLE_AGE: i32 = 120;

/// What the registration form sends (`AuthRegisterFormCore.tsx` `handleRegisterSubmit`). The
/// password is a secret and `Debug` shows neither it nor the e-mail address or the date of
/// birth.
#[derive(Clone, Default)]
pub struct RegistrationForm {
    /// Only on instances where people sign in with an e-mail address.
    pub email: Option<String>,
    /// `None` on an e-mail instance lets the server pick one.
    pub username: Option<String>,
    /// The display name, when one was typed.
    pub global_name: Option<String>,
    pub password: SecretString,
    /// `YYYY-MM-DD`, only when the instance collects it.
    pub date_of_birth: Option<String>,
    /// The code of the admin's registration link the form was opened with (#1550). The
    /// session sets it from [`Registration::link`] when it sends the form; the UI leaves it
    /// `None`.
    pub registration_url_code: Option<String>,
}

impl fmt::Debug for RegistrationForm {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        let redacted = |value: &Option<String>| value.as_ref().map(|_| "<redacted>");
        f.debug_struct("RegistrationForm")
            .field("email", &redacted(&self.email))
            .field("username", &self.username)
            .field("global_name", &self.global_name)
            .field("password", &"<redacted>")
            .field("date_of_birth", &redacted(&self.date_of_birth))
            .field(
                "registration_url_code",
                &redacted(&self.registration_url_code),
            )
            .finish()
    }
}

impl RegistrationForm {
    /// The request body: the form, and `consent`, which the original always sends `true`
    /// (the form says creating the account accepts the instance's terms, when it has any).
    #[must_use]
    pub fn request(&self) -> RegisterRequest {
        RegisterRequest {
            email: self.email.clone(),
            username: self.username.clone(),
            global_name: self.global_name.clone(),
            password: Some(self.password.expose_secret().to_owned()),
            date_of_birth: self.date_of_birth.clone(),
            consent: true,
            registration_url_code: self.registration_url_code.clone(),
        }
    }
}

/// Why the last registration did not go through, when it is not about one field. The UI owns
/// the wording.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum RegistrationError {
    /// 429: the original shows "You're being rate limited. Wait … before trying again." above
    /// the form (`useAuthForm` `rateLimitAsFormError`).
    RateLimited(Duration),
    /// The instance asked for a captcha the client could not solve (the login's message).
    CaptchaRequired,
    /// The instance could not be reached.
    Network(String),
    /// The server refused with this message (a closed registration, a blocked address, a
    /// server error): the original shows the server's text under the first field
    /// (`getAuthErrorMessage`).
    Refused(String),
}

impl RegistrationError {
    /// Maps a failed `Discover` or `Register` request.
    pub(crate) fn from_failure(error: &CoreError) -> Self {
        match error {
            CoreError::RateLimited { retry_after } => Self::RateLimited(*retry_after),
            CoreError::CaptchaRequired { .. } => Self::CaptchaRequired,
            CoreError::Network(detail) => Self::Network(detail.clone()),
            CoreError::Http { message, .. } if !message.trim().is_empty() => {
                Self::Refused(message.clone())
            }
            other => Self::Refused(other.to_string()),
        }
    }
}

/// One field's error from the server, as the form shows it under that field.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct FieldError {
    /// The request field (`email`, `username`, `password`, `date_of_birth`, `consent`, ...).
    pub path: String,
    /// The server's messages for it, joined by a space (`useAuthForm` `collectFieldErrors`).
    pub message: String,
}

/// The server's field errors grouped by field, in the order the fields first appear.
#[must_use]
pub fn collect_field_errors(errors: &[ApiFieldError]) -> Vec<FieldError> {
    let mut fields: Vec<FieldError> = Vec::new();
    for error in errors {
        let message = error.message.trim();
        if message.is_empty() {
            continue;
        }
        match fields.iter_mut().find(|field| field.path == error.path) {
            Some(field) => {
                field.message.push(' ');
                field.message.push_str(message);
            }
            None => fields.push(FieldError {
                path: error.path.clone(),
                message: message.to_owned(),
            }),
        }
    }
    fields
}

/// How long registration stays blocked on this machine after the server refused a date of
/// birth under its minimum age (#1352): a day, as the original's `markAgeBlocked`
/// (`AccountEntryStorage.ts`, `MS_PER_DAY`).
pub const AGE_BLOCK: Duration = Duration::from_secs(24 * 60 * 60);

/// Whether the server's `errors` refuse the date of birth as under the instance's minimum age
/// (`date_of_birth` with `MUST_BE_MINIMUM_AGE`, `AuthRegistration.ts`).
#[must_use]
pub fn age_refusal(errors: &[ApiFieldError]) -> bool {
    errors.iter().any(|error| {
        error.path == "date_of_birth"
            && error.code.as_deref() == Some(fluxer_proto::errors::validation::MUST_BE_MINIMUM_AGE)
    })
}

/// The longest registration link code the server takes (`registration_url_code`, 128).
pub const MAX_REGISTRATION_LINK_CODE: usize = 128;

/// The code of an admin's registration link (#1550): `<web app>/register?registration_url=<code>`
/// (`buildAdminIssuedRegistrationUrl`), read as the original's `readRegistrationUrlCode` does
/// (trimmed, not empty). It opens the registration form on a closed instance and goes with the
/// form as `registration_url_code`. `Debug` hides it: whoever has it can create an account.
#[derive(Clone, PartialEq, Eq)]
pub struct RegistrationLinkCode(String);

impl RegistrationLinkCode {
    /// `raw` trimmed, when it is 1 to [`MAX_REGISTRATION_LINK_CODE`] characters.
    #[must_use]
    pub fn new(raw: &str) -> Option<Self> {
        let code = raw.trim();
        (!code.is_empty() && code.chars().count() <= MAX_REGISTRATION_LINK_CODE)
            .then(|| Self(code.to_owned()))
    }

    /// The code, for the request.
    #[must_use]
    pub fn as_str(&self) -> &str {
        &self.0
    }
}

impl fmt::Debug for RegistrationLinkCode {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str("RegistrationLinkCode(…)")
    }
}

/// The registration side of the session.
#[derive(Clone, Debug, Default)]
pub struct Registration {
    /// The login screen shows the registration form ("Need an account? Register") rather than
    /// the sign-in form.
    pub open: bool,
    /// The instance's registration settings, once its discovery document is known. Forgotten
    /// when the instance changes.
    pub policy: Option<RegistrationPolicy>,
    /// The server's errors of the last attempt, by field.
    pub field_errors: Vec<FieldError>,
    /// Why the last attempt failed, when it was not about a field.
    pub error: Option<RegistrationError>,
    /// The instance registered the account and an admin has to approve it
    /// (`AuthRegisterFormCore.tsx` `pendingApprovalUserId`): the form gives way to a notice.
    pub pending_approval: bool,
    /// Held only between `SubmitRegistration` and the `Register` request, while discovery
    /// runs.
    pub(crate) form: Option<RegistrationForm>,
    /// The username helpers (#1351): suggestions and the availability check.
    pub helpers: UsernameHelpers,
    /// The password of the form on its way, kept only on an instance where people sign in
    /// with a username, for the recovery kit offered once the account exists (#1352,
    /// `offerRecoveryKit`). Dropped with any other answer.
    pub(crate) kit_password: Option<SecretString>,
    /// The new account's password, from its sign-up until the store asks for its recovery
    /// kit right after ([`Registration::take_signup_kit`]).
    pub(crate) signup_kit: Option<SecretString>,
    /// The server refused the date of birth as under its minimum age (#1352): the store
    /// blocks registration on this machine ([`Registration::take_age_refusal`]).
    pub(crate) age_refused: bool,
    /// The admin's registration link the form was opened with (#1550,
    /// `UserAction::OpenRegistrationLink`): the form opens on a closed instance and sends its
    /// code. Dropped when the form closes, at a login and when the instance changes.
    pub link: Option<RegistrationLinkCode>,
}

impl Registration {
    /// Forgets the outcome of the last attempt.
    pub(crate) fn clear_outcome(&mut self) {
        self.field_errors.clear();
        self.error = None;
        self.pending_approval = false;
    }

    /// The new account's password, once, right after a sign-up on an instance where people
    /// sign in with a username: the store creates the recovery kit with it and shows it
    /// (#1352, `createRecoveryKitWithPasswordAndOpen`).
    pub(crate) fn take_signup_kit(&mut self) -> Option<SecretString> {
        self.signup_kit.take()
    }

    /// Keeps `password` for [`Registration::take_signup_kit`].
    pub(crate) fn offer_kit(&mut self, password: Option<SecretString>) {
        self.signup_kit = password;
    }

    /// Notes a refusal of the last attempt by the server's `errors`: whether it was the date
    /// of birth under the minimum age ([`age_refusal`]).
    pub(crate) fn refused(&mut self, errors: &[ApiFieldError]) {
        self.field_errors = collect_field_errors(errors);
        self.age_refused |= age_refusal(errors);
    }

    /// Whether the last refusal was the date of birth under the minimum age, once.
    pub(crate) fn take_age_refusal(&mut self) -> bool {
        std::mem::take(&mut self.age_refused)
    }

    /// The server's error for `path`, if it named that field.
    #[must_use]
    pub fn field_error(&self, path: &str) -> Option<&str> {
        self.field_errors
            .iter()
            .find(|field| field.path == path)
            .map(|field| field.message.as_str())
    }

    /// Public registration is closed on this instance and the form was not opened with an
    /// admin's registration link (`isPublicRegistrationClosed`: `mode === 'closed' &&
    /// !registrationUrlCode`).
    #[must_use]
    pub fn closed(&self) -> bool {
        self.link.is_none()
            && self
                .policy
                .as_ref()
                .is_some_and(|policy| policy.mode == fluxer_proto::RegistrationMode::Closed)
    }
}

/// The username helper's error (`AuthRegisterFormCore.tsx` `helperTextState`), checked on the
/// trimmed text once something is typed: longer than [`MAX_USERNAME_LENGTH`], or not only
/// letters, digits and underscores.
#[must_use]
pub fn username_error(username: &str) -> Option<UsernameError> {
    let username = username.trim();
    if username.is_empty() {
        None
    } else if username.chars().count() > MAX_USERNAME_LENGTH {
        Some(UsernameError::TooLong)
    } else if !username
        .chars()
        .all(|c| c.is_ascii_alphanumeric() || c == '_')
    {
        Some(UsernameError::Characters)
    } else {
        None
    }
}

/// See [`username_error`].
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum UsernameError {
    /// "Username must be 32 characters or fewer".
    TooLong,
    /// "Only letters, numbers, and underscores".
    Characters,
}

/// The date of birth typed in the three fields as `YYYY-MM-DD`, when each is a number of the
/// right size (`isPlausibleDateOfBirthInput`'s shape check) and it is a real date, before
/// `today` and at most [`MAXIMUM_PLAUSIBLE_AGE`] years before it (`isPlausibleDateOfBirth`).
/// `None` otherwise.
#[must_use]
pub fn date_of_birth(year: &str, month: &str, day: &str, today: time::Date) -> Option<String> {
    let number = |text: &str, digits: usize| {
        let text = text.trim();
        (!text.is_empty() && text.len() <= digits && text.chars().all(|c| c.is_ascii_digit()))
            .then(|| text.parse::<i32>().ok())
            .flatten()
    };
    let (year, month, day) = (number(year, 4)?, number(month, 2)?, number(day, 2)?);
    let month = time::Month::try_from(u8::try_from(month).ok()?).ok()?;
    let date = time::Date::from_calendar_date(year, month, u8::try_from(day).ok()?).ok()?;
    // `dateKey`: the comparison is on year·10000 + month·100 + day, so the bound 120 years
    // back needs no real date (29 February).
    let key = |year: i32, month: time::Month, day: u8| {
        year * 10_000 + i32::from(u8::from(month)) * 100 + i32::from(day)
    };
    let born = key(date.year(), date.month(), date.day());
    let now = key(today.year(), today.month(), today.day());
    let oldest = key(
        today.year() - MAXIMUM_PLAUSIBLE_AGE,
        today.month(),
        today.day(),
    );
    (born < now && born >= oldest).then(|| {
        format!(
            "{:04}-{:02}-{:02}",
            date.year(),
            u8::from(date.month()),
            date.day()
        )
    })
}

/// How long after the last edit of the display name the suggestions are asked for
/// (`useUsernameSuggestions` `SUGGESTION_DEBOUNCE_MS`).
pub const SUGGESTION_DELAY: Duration = Duration::from_millis(300);
/// How long after the last edit of the username its availability is asked for
/// (`useUsernameAvailability` `CHECK_DELAY_MS`).
pub const AVAILABILITY_DELAY: Duration = Duration::from_millis(350);

/// Whether the username typed is free (`useUsernameAvailability`), on an instance with unique
/// usernames.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Availability {
    /// Nothing to say: no well-formed username, no unique usernames, or no answer for it.
    #[default]
    Idle,
    /// Its request is waiting for the delay or on its way.
    Checking,
    /// "This username is available".
    Available,
    /// "This username is already taken": "Create account" is disabled.
    Taken,
}

/// The registration form's username helpers (#1351; `AuthRegisterFormCore.tsx`,
/// `useUsernameSuggestions`, `useUsernameAvailability`): the names typed, the instance's
/// suggestions for the display name while the username is empty, and whether the username is
/// free. Each request goes its delay after the last edit; an answer for a name no longer typed
/// is dropped.
#[derive(Clone, Debug, Default)]
pub struct UsernameHelpers {
    /// The display name typed.
    global_name: String,
    /// The username typed, trimmed.
    username: String,
    /// The suggestions for [`Self::global_name`].
    suggestions: Vec<String>,
    /// The answer about `checked`, or `Checking`.
    availability: Availability,
    /// The username [`Self::availability`] is about.
    checked: String,
    pub(crate) suggest_timer: Option<crate::ids::TimerId>,
    pub(crate) check_timer: Option<crate::ids::TimerId>,
    /// The requests on their way, with the name each asked about.
    pub(crate) suggest_request: Option<(crate::ids::EffectId, String)>,
    pub(crate) check_request: Option<(crate::ids::EffectId, String)>,
}

impl UsernameHelpers {
    /// "How about: <name>": the one suggestion, while the username is empty (the original
    /// offers one only when the instance answered exactly one).
    #[must_use]
    pub fn suggestion(&self) -> Option<&str> {
        match self.suggestions.as_slice() {
            [only] if self.username.is_empty() => Some(only),
            _ => None,
        }
    }

    /// Whether the username typed is free.
    #[must_use]
    pub fn availability(&self) -> Availability {
        if self.checked == self.username && !self.username.is_empty() {
            self.availability
        } else {
            Availability::Idle
        }
    }

    /// The names typed changed: what to ask for, after its delay. `unique` is the instance's
    /// unique usernames (the availability check runs only there).
    pub(crate) fn edit(
        &mut self,
        global_name: &str,
        username: &str,
        unique: bool,
        effects: &mut crate::effect::Effects<'_>,
    ) {
        let username = username.trim().to_owned();
        let name_changed = self.global_name != global_name;
        let username_changed = self.username != username;
        self.global_name = global_name.to_owned();
        self.username = username;
        if !self.username.is_empty() {
            // A username typed: no suggestions (`setSuggestions([])`).
            self.suggestions.clear();
            self.suggest_timer = None;
            self.suggest_request = None;
        } else if name_changed || username_changed {
            self.suggest_timer = Some(effects.schedule(SUGGESTION_DELAY));
        }
        if username_changed {
            self.check_timer = None;
            self.check_request = None;
            self.availability = Availability::Idle;
            self.checked.clone_from(&self.username);
            if unique && !self.username.is_empty() && username_error(&self.username).is_none() {
                self.availability = Availability::Checking;
                self.check_timer = Some(effects.schedule(AVAILABILITY_DELAY));
            }
        }
    }

    /// Whether `timer` is one of the helpers'.
    #[must_use]
    pub(crate) fn owns_timer(&self, timer: crate::ids::TimerId) -> bool {
        self.suggest_timer == Some(timer) || self.check_timer == Some(timer)
    }

    /// A delay ran out: its request goes (no suggestions for an empty display name).
    pub(crate) fn timer(
        &mut self,
        timer: crate::ids::TimerId,
        effects: &mut crate::effect::Effects<'_>,
    ) {
        if self.suggest_timer == Some(timer) {
            self.suggest_timer = None;
            let name = self.global_name.trim().to_owned();
            if name.is_empty() {
                self.suggestions.clear();
                self.suggest_request = None;
            } else {
                let id = effects.api(crate::effect::ApiRequest::UsernameSuggestions {
                    global_name: self.global_name.clone(),
                });
                self.suggest_request = Some((id, self.global_name.clone()));
            }
        }
        if self.check_timer == Some(timer) {
            self.check_timer = None;
            let id = effects.api(crate::effect::ApiRequest::UsernameAvailability {
                username: self.username.clone(),
            });
            self.check_request = Some((id, self.username.clone()));
        }
    }

    /// The instance's suggestions for `global_name`.
    pub(crate) fn suggested(&mut self, global_name: &str, suggestions: &[String]) {
        if self
            .suggest_request
            .as_ref()
            .is_some_and(|(_, asked)| asked == global_name)
            && self.global_name == global_name
        {
            self.suggest_request = None;
            self.suggestions = if self.username.is_empty() {
                suggestions.to_vec()
            } else {
                Vec::new()
            };
        }
    }

    /// The instance's answer about `username`.
    pub(crate) fn checked(&mut self, username: &str, available: bool) {
        if self
            .check_request
            .as_ref()
            .is_some_and(|(_, asked)| asked == username)
            && self.username == username
        {
            self.check_request = None;
            self.availability = if available {
                Availability::Available
            } else {
                Availability::Taken
            };
        }
    }

    /// A request of the helpers failed: it says nothing (the original logs it). `true` when
    /// `id` was one of theirs.
    pub(crate) fn failed(&mut self, id: crate::ids::EffectId) -> bool {
        if self
            .suggest_request
            .as_ref()
            .is_some_and(|(own, _)| *own == id)
        {
            self.suggest_request = None;
            self.suggestions.clear();
            return true;
        }
        if self
            .check_request
            .as_ref()
            .is_some_and(|(own, _)| *own == id)
        {
            self.check_request = None;
            self.availability = Availability::Idle;
            return true;
        }
        false
    }
}
