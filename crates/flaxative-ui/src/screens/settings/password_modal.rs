//! "Update your password" on a username instance (Settings plan, Task 15; spec §8.2, D10):
//! `fork:fluxer_app/src/features/user/components/modals/PasswordChangeModal.tsx`, its
//! `changePassword` stage, the one the original opens at once when people sign in with a
//! username (`usesSudo`).
//!
//! The store says whether it is open, whether the request is on its way and why it refused
//! (`app.user_settings.account.password`); what is valid is its `check_password` (8 to 256
//! characters, the two fields equal). "Change password" answers only while that check
//! passes; Enter in a field always submits, so the store's refusal ("The passwords don't
//! match.") shows under the field it is about. The identity check the request may need is
//! drawn above by the shell (`app::view`). The fields are secure inputs; their text lives in
//! the page's [`State`] as `Typed` and leaves it only in `AccountAction::SubmitPassword`.

use flaxative_core::App;
use flaxative_core::settings::Typed;
use flaxative_core::settings::account::{PasswordError, check_password};
use flaxative_i18n::{msg, t};
use iced::widget::Column;

use super::account::{AccountMessage, PasswordField, State};
use crate::Element;
use crate::theme::palette;
use crate::widgets::{button, modal, text_input};

/// `UPDATE_YOUR_PASSWORD_DESCRIPTOR` (`PasswordChangeModal.tsx:42`).
pub const TITLE: &str = msg!("Update your password");
/// `PasswordChangeModal.tsx:201`.
pub const DESCRIPTION: &str = msg!("Choose a new password.");
/// `NEW_PASSWORD_DESCRIPTOR` (`i18n/utils/CommonMessageDescriptors.ts:872`).
pub const NEW_PASSWORD: &str = msg!("New password");
/// `CONFIRM_NEW_PASSWORD_DESCRIPTOR` (`CommonMessageDescriptors.ts:876`).
pub const CONFIRM_NEW_PASSWORD: &str = msg!("Confirm new password");
/// The footer (`PasswordChangeModal.tsx:277,284`).
pub const CANCEL: &str = msg!("Cancel");
pub const CHANGE_PASSWORD: &str = msg!("Change password");
/// The widget ids of the fields; the first takes the keyboard focus when the modal opens.
pub const NEW_PASSWORD_ID: &str = "password-modal-new";
pub const CONFIRM_ID: &str = "password-modal-confirm";

/// `Modal.ContentLayout { gap: 1rem }`; `Modal.InputGroup`'s gap.
const CONTENT_GAP: f32 = 16.0;
/// The placeholder: 32 bullets (`'•'.repeat(32)`).
const PLACEHOLDER_LENGTH: usize = 32;

/// One field of the modal.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct FieldModel {
    pub label: &'static str,
    pub placeholder: String,
    /// Masked (`type="password"`): always.
    pub secure: bool,
    /// The store's refusal that is about this field.
    pub error: Option<String>,
}

/// A core message as shown, in the interface language (the core's text is source text).
fn shown(text: &str) -> String {
    flaxative_i18n::lookup(None, text)
        .unwrap_or(text)
        .to_owned()
}

/// What the modal shows. It never holds what was typed.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct PasswordModalModel {
    pub title: &'static str,
    pub description: &'static str,
    /// "New password", "Confirm new password".
    pub fields: [FieldModel; 2],
    /// "Change password" answers: the store's check passes and nothing is on its way.
    pub can_submit: bool,
    /// The request is on its way (the identity check may be asking): the button spins.
    pub submitting: bool,
}

/// The modal while the store has it open, with what `state` holds typed.
#[must_use]
pub fn model(app: &App, state: &State) -> Option<PasswordModalModel> {
    let open = app.user_settings.account.password.as_ref()?;
    let (new_error, confirm_error) = match &open.error {
        Some(PasswordError::Mismatch) => (None, Some(shown(PasswordError::Mismatch.text()))),
        Some(error) => (Some(shown(error.text())), None),
        None => (None, None),
    };
    let field = |label, error| FieldModel {
        label,
        placeholder: "•".repeat(PLACEHOLDER_LENGTH),
        secure: true,
        error,
    };
    let valid = check_password(
        state.field(PasswordField::New),
        state.field(PasswordField::Confirm),
    )
    .is_ok();
    Some(PasswordModalModel {
        title: TITLE,
        description: DESCRIPTION,
        fields: [
            field(NEW_PASSWORD, new_error),
            field(CONFIRM_NEW_PASSWORD, confirm_error),
        ],
        can_submit: valid && !open.submitting,
        submitting: open.submitting,
    })
}

/// The card: `Modal.Root size="small"`, the description, the two fields, "Cancel" and
/// "Change password".
pub fn view<'a>(model: &PasswordModalModel, state: &State) -> Element<'a, AccountMessage> {
    let mut content = Column::new()
        .spacing(CONTENT_GAP)
        .push(modal::description(t(model.description).to_owned()));
    for (field, (which, id)) in model.fields.iter().zip([
        (PasswordField::New, NEW_PASSWORD_ID),
        (PasswordField::Confirm, CONFIRM_ID),
    ]) {
        let mut input = text_input::input(&field.placeholder, state.field(which))
            .id(id)
            .secure(field.secure)
            .on_submit(AccountMessage::SubmitPassword);
        if !model.submitting {
            input =
                input.on_input(move |text| AccountMessage::PasswordInput(which, Typed::new(text)));
        }
        content = content.push(text_input::field(
            t(field.label),
            input,
            field.error.clone(),
        ));
    }
    let cancel = button::secondary(t(CANCEL));
    let submit: Element<'a, AccountMessage> = if model.submitting {
        super::account::spinning(
            button::primary(t(CHANGE_PASSWORD)).width(iced::Length::Shrink),
            palette::button::primary,
        )
    } else {
        button::primary(t(CHANGE_PASSWORD))
            .width(iced::Length::Shrink)
            .on_press_maybe(model.can_submit.then_some(AccountMessage::SubmitPassword))
            .into()
    };
    let cancel = if model.submitting {
        cancel
    } else {
        cancel.on_press(AccountMessage::ClosePassword)
    };
    modal::card(
        t(model.title),
        Some(AccountMessage::ClosePassword),
        content.into(),
        vec![cancel.into(), submit],
        modal::SMALL,
    )
}
