//! "Verify it's you", the identity check (Server administration 33; spec §3.9, §12):
//! `fork:fluxer_app/src/features/auth/components/modals/SudoVerificationModal.{tsx,module.css}`.
//!
//! The store opens it when a request it marks sudo-capable (delete community, transfer
//! ownership, the Moderation tab's 2FA requirement) is refused with `SUDO_MODE_REQUIRED`, and
//! says how the account answers ([`flaxative_core::admin::sudo::model`]): the masked "Password"
//! field for an account without two-factor authentication, the "Authenticator code" field
//! ("6-digit code") with one, or, when the account has neither, the original's "No
//! verification methods available" box and no footer (`Modal.DismissFooter` draws nothing on
//! the desktop: the header's X closes it).
//!
//! What is typed lives only in this view's [`State`], as a [`SecretString`] that prints as
//! redacted, and leaves it in the one [`SudoAction::Submit`] that "Verify" (or Enter) sends:
//! the field is empty again afterwards, so a refused answer shows its error under an empty
//! field. Neither [`SudoModalModel`] nor [`Message`]'s `Debug` ever holds the text. "Cancel",
//! the X, Escape and the backdrop send [`SudoAction::Cancel`]; while an answer is on its way
//! both buttons wait (the original's `disabled={isVerifying}`).
//!
//! The application shell draws it over everything, the settings screens included
//! (`app::view`). The field takes the keyboard focus when the modal opens and again when a
//! refused answer comes back ([`State::sync`], the original's `autoFocus`), and Escape
//! cancels on its first press, focused field or not. Over the main screen it is a modal
//! layer ([`crate::screens::main::Modal::Sudo`]): no keybind runs and no key typed goes to
//! the composer while it is open.

use std::fmt;

use flaxative_core::admin::sudo::{self as core_sudo, SudoModel};
use flaxative_core::admin::{AdminAction, SudoAction, SudoAnswer, SudoMethod};
use flaxative_core::{App, UserAction};
use iced::widget::text::LineHeight;
use iced::widget::{Column, column, container, text};
use iced::{Fill, Pixels, border};
use secrecy::{ExposeSecret, SecretString};

use crate::Element;
use crate::theme::Theme;
use crate::theme::fonts::FONT_SANS_SEMIBOLD;
use crate::widgets::{button, modal, text_input};

/// `.unavailable { gap: 0.5rem; padding: 0.75rem; border-radius: 0.5rem }`.
const UNAVAILABLE_GAP: f32 = 8.0;
const UNAVAILABLE_PADDING: f32 = 12.0;
const UNAVAILABLE_RADIUS: f32 = 8.0;
/// `.unavailableTitle { font-size: 0.9375rem; font-weight: 600 }`.
const UNAVAILABLE_TITLE_SIZE: f32 = 15.0;
/// `.unavailable { font-size: 0.875rem }`.
const UNAVAILABLE_BODY_SIZE: f32 = 14.0;
/// `Modal.ContentLayout { gap: 1rem }`.
const CONTENT_GAP: f32 = 16.0;

/// The widget id of the field, which takes the keyboard focus when the modal opens.
pub const FIELD_ID: &str = "sudo-modal-field";

/// What has been typed into the open modal's field. Its `Debug` shows no text.
#[derive(Clone, Default)]
pub struct State {
    field: Option<SecretString>,
    /// At the last [`State::sync`]: the field was shown, and whether an answer was then on
    /// its way.
    shown: Option<bool>,
}

impl fmt::Debug for State {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("State")
            .field("filled", &self.filled())
            .finish()
    }
}

impl State {
    /// The field has text.
    #[must_use]
    pub fn filled(&self) -> bool {
        self.field
            .as_ref()
            .is_some_and(|field| !field.expose_secret().is_empty())
    }

    /// Forgets what was typed once the store has no identity check open, and names the
    /// field when it has to take the keyboard focus: when the modal with a field has just
    /// opened, and when a refused answer has come back (the field waited while it was on
    /// its way).
    pub fn sync(&mut self, app: &App) -> Option<&'static str> {
        if app.admin.sudo.prompt.is_none() {
            self.field = None;
        }
        let now = core_sudo::model(app)
            .filter(|shown| shown.method.is_some())
            .map(|shown| shown.submitting);
        let before = std::mem::replace(&mut self.shown, now);
        match (before, now) {
            (None | Some(true), Some(false)) => Some(FIELD_ID),
            _ => None,
        }
    }

    /// The text of the field, for the input widget only.
    fn text(&self) -> &str {
        self.field
            .as_ref()
            .map_or("", |field| field.expose_secret())
    }
}

/// The field of the modal (`Input` of `SudoVerificationModal.tsx`).
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct FieldModel {
    pub method: SudoMethod,
    /// "Password" or "Authenticator code".
    pub label: String,
    /// "6-digit code" for the code, none for the password.
    pub placeholder: String,
    /// Masked (`type="password"`): the password only.
    pub secure: bool,
}

/// What the modal shows. It never holds what was typed: only whether something was.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct SudoModalModel {
    /// "Verify it's you".
    pub title: String,
    /// "For your security, please confirm it's you to continue."
    pub description: String,
    /// The field; `None` when the account has no method this client offers.
    pub field: Option<FieldModel>,
    /// "No verification methods available" and its body, in place of the field.
    pub unavailable: Option<(String, String)>,
    /// Under the field: the last answer's refusal, or an empty field's text.
    pub error: Option<String>,
    /// The field has text.
    pub filled: bool,
    /// An answer is on its way: both buttons wait.
    pub submitting: bool,
    /// "Cancel".
    pub cancel: String,
    /// "Verify"; `None` with no method (then there is no footer).
    pub submit: Option<String>,
}

/// What the user did in the modal. `Debug` never prints the typed text.
#[derive(Clone)]
pub enum Message {
    /// The field's new text.
    Input(SecretString),
    /// "Verify", or Enter in the field.
    Submit,
    /// "Cancel", the header's X, Escape, the backdrop.
    Cancel,
}

impl fmt::Debug for Message {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Input(_) => f.write_str("Input(…)"),
            Self::Submit => f.write_str("Submit"),
            Self::Cancel => f.write_str("Cancel"),
        }
    }
}

/// The modal, while the store holds a request for the identity check.
#[must_use]
pub fn model(app: &App, state: &State) -> Option<SudoModalModel> {
    let SudoModel {
        title,
        description,
        method,
        field_label,
        placeholder,
        unavailable,
        error,
        submitting,
        cancel,
        submit,
    } = core_sudo::model(app)?;
    let field = method.map(|method| FieldModel {
        method,
        label: field_label.unwrap_or_default().to_owned(),
        placeholder: placeholder.unwrap_or_default().to_owned(),
        secure: method == SudoMethod::Password,
    });
    Some(SudoModalModel {
        title: title.to_owned(),
        description: description.to_owned(),
        filled: field.is_some() && state.filled(),
        field,
        unavailable: unavailable.map(|(title, body)| (title.to_owned(), body.to_owned())),
        error,
        submitting,
        cancel: cancel.to_owned(),
        submit: submit.map(str::to_owned),
    })
}

/// Applies `message` to the open modal and says what the store is told.
pub fn update(state: &mut State, message: Message, app: &App) -> Vec<UserAction> {
    let sudo = |action| vec![UserAction::Admin(AdminAction::Sudo(action))];
    let Some(shown) = model(app, state) else {
        state.field = None;
        return Vec::new();
    };
    match message {
        Message::Input(text) => {
            if shown.field.is_some() {
                state.field = Some(text);
            }
            Vec::new()
        }
        Message::Submit => {
            let Some(field) = shown.field.filter(|_| !shown.submitting) else {
                return Vec::new();
            };
            // The text leaves the view here, and only here.
            let secret = state
                .field
                .take()
                .unwrap_or_else(|| SecretString::from(String::new()));
            let answer = match field.method {
                SudoMethod::Password => SudoAnswer::Password(secret),
                SudoMethod::Totp => SudoAnswer::Totp(secret),
            };
            sudo(SudoAction::Submit(answer))
        }
        Message::Cancel => {
            state.field = None;
            sudo(SudoAction::Cancel)
        }
    }
}

/// `base` with the modal over it, while the store has the identity check open.
pub fn over<'a, M: Clone + 'a>(
    base: Element<'a, M>,
    app: &App,
    state: &'a State,
    wrap: impl Fn(Message) -> M + Clone + 'a,
) -> Element<'a, M> {
    match model(app, state) {
        // Escape cancels before the focused field can take it to unfocus itself.
        Some(shown) => crate::screens::main::screenshare::picker::on_escape_first(
            modal::over(
                base,
                view(&shown, state).map(wrap.clone()),
                wrap(Message::Cancel),
            ),
            wrap(Message::Cancel),
        ),
        // The same widgets with nothing in them, so that the check opening or closing leaves
        // the screen's widget state alone (#552).
        None => {
            crate::screens::main::screenshare::picker::inert(crate::widgets::covered::alone(base))
        }
    }
}

/// The card: `Modal.Root size="small"`, the description, the field or the unavailable box,
/// "Cancel" and "Verify".
pub fn view<'a>(model: &SudoModalModel, state: &'a State) -> Element<'a, Message> {
    let mut content = Column::new()
        .spacing(CONTENT_GAP)
        .push(modal::description(model.description.clone()));
    if let Some(field) = &model.field {
        let mut input = text_input::input(&field.placeholder, state.text())
            .id(FIELD_ID)
            .secure(field.secure)
            .on_submit(Message::Submit);
        if !model.submitting {
            input = input.on_input(|text| Message::Input(SecretString::from(text)));
        }
        content = content.push(text_input::field(&field.label, input, model.error.clone()));
    } else if let Some((title, body)) = &model.unavailable {
        content = content.push(unavailable(title, body));
    }
    let footer: Vec<Element<'a, Message>> = match &model.submit {
        Some(submit) => {
            let cancel = button::secondary(&model.cancel);
            let verify = button::primary(submit);
            if model.submitting {
                vec![cancel.into(), verify.into()]
            } else {
                vec![
                    cancel.on_press(Message::Cancel).into(),
                    verify.on_press(Message::Submit).into(),
                ]
            }
        }
        None => Vec::new(),
    };
    modal::card(
        &model.title,
        Some(Message::Cancel),
        content.into(),
        footer,
        modal::SMALL,
    )
}

/// `.unavailable`: the title and body on `--background-secondary-alt`.
fn unavailable<'a>(title: &str, body: &str) -> Element<'a, Message> {
    container(
        column![
            text(title.to_owned())
                .size(UNAVAILABLE_TITLE_SIZE)
                .font(FONT_SANS_SEMIBOLD)
                .style(|theme: &Theme| text::Style {
                    color: Some(theme.colors().text_primary),
                }),
            text(body.to_owned())
                .size(UNAVAILABLE_BODY_SIZE)
                .line_height(LineHeight::Absolute(Pixels(modal::DESCRIPTION_LINE)))
                .style(|theme: &Theme| text::Style {
                    color: Some(theme.colors().text_primary_muted),
                }),
        ]
        .spacing(UNAVAILABLE_GAP),
    )
    .width(Fill)
    .padding(UNAVAILABLE_PADDING)
    .style(|theme: &Theme| container::Style {
        background: Some(theme.colors().background_secondary_alt.into()),
        border: border::rounded(UNAVAILABLE_RADIUS),
        ..container::Style::default()
    })
    .into()
}
