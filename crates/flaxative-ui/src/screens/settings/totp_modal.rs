//! The authenticator app's two modals (Settings spec §8.5, row 30):
//! "Set up authenticator app" (`fork:fluxer_app/src/features/auth/components/modals/
//! MfaTotpEnableModal.{tsx,module.css}`) and "Remove authenticator app"
//! (`MfaTotpDisableModal.tsx`).
//!
//! The set-up modal is open from "Set up" on; the runtime prepares the secret and its
//! `otpauth://` text reaches the store's modal state only (`TotpSetup::otpauth`). From that
//! text the modal draws, each time it is drawn, the QR code (`widgets::qr`, quads, never an
//! image) and the setup key grouped by four with its copy button, then asks for the code.
//! Until the text arrives the code's place shows the spinner. Closing the modal drops all of
//! it: the store forgets the text, the screen forgets the code typed (`security::sync`).
//!
//! A wrong code keeps the modal open with the store's text under the field, and so does any
//! other refusal (among them "Open the set-up again: the secret is gone.").
//!
//! The set-up field takes the six digits of a code: anything else typed is left out and the
//! seventh digit is not taken (`MFA_CODE_DIGIT_COUNT`). Turning off takes a code from the app
//! or a backup code (`xxxx-xxxx`), as typed.

use std::fmt;

use flaxative_core::App;
use flaxative_core::settings::Typed;
use flaxative_core::settings::security::{SecurityAction, TotpModal, setup_key};
use flaxative_i18n::{msg, t};
use iced::widget::text::LineHeight;
use iced::widget::{Column, button, column, container, row, svg, text};
use iced::{Center, Fill, Length, Pixels, border};
use secrecy::{ExposeSecret, SecretString};

use super::Outcome;
use super::security::{CANCEL, CONTINUE, Kind, State, submit_button};
use crate::Element;
use crate::theme::fonts::{FONT_MONO, FONT_SANS_MEDIUM};
use crate::theme::icons::{self, IconName};
use crate::theme::{Theme, palette};
use crate::widgets::{button as buttons, modal, qr, text_input};

/// `SETUP_AUTHENTICATOR_APP_DESCRIPTOR` (`MfaTotpEnableModal.tsx:37`).
pub const SET_UP_AUTHENTICATOR_APP: &str = msg!("Set up authenticator app");
/// `MfaTotpEnableModal.tsx:97` (the desktop text; the mobile one is for phones).
pub const SCAN_THE_QR_CODE: &str = msg!("Scan the QR code with your authenticator app.");
/// `SETUP_KEY_DESCRIPTOR` (`MfaTotpEnableModal.tsx:49`).
pub const SETUP_KEY: &str = msg!("Setup key");
/// `CODE_DESCRIPTOR` (`i18n/utils/CommonMessageDescriptors.ts:868`).
pub const CODE: &str = msg!("Code");
/// `TOTP_ENABLE_CODE_HELPER_DESCRIPTOR` (`MfaTotpEnableModal.tsx:45`) with
/// `MFA_CODE_DIGIT_COUNT = 6` (`app/config/I18nDisplayConstants.ts:75`).
pub const ENABLE_HELPER: &str = msg!("Enter the 6-digit code from your authenticator app.");
/// `REMOVE_AUTHENTICATOR_APP_DESCRIPTOR` (`MfaTotpDisableModal.tsx:27`).
pub const REMOVE_AUTHENTICATOR_APP: &str = msg!("Remove authenticator app");
/// `TOTP_DISABLE_CODE_HELPER_DESCRIPTOR` (`MfaTotpDisableModal.tsx:35`) with six digits.
pub const DISABLE_HELPER: &str =
    msg!("Enter the 6-digit code from your authenticator app or one of your backup codes.");
/// `MFA_CODE_DIGIT_COUNT`.
pub const DIGITS: usize = 6;
/// The code field's widget id.
pub const CODE_ID: &str = "totp-code-field";

/// `Modal.ContentLayout { gap: 1rem }`.
const CONTENT_GAP: f32 = 16.0;
/// `.qrContainer { gap: 0.75rem; padding: 0.75rem; border-radius: 0.5rem }`.
const BOX_GAP: f32 = 12.0;
const BOX_PADDING: f32 = 12.0;
const BOX_RADIUS: f32 = 8.0;
/// `.qrCode { padding: 0.5rem; border-radius: 0.5rem; background-color: white }`.
const PLATE_PADDING: f32 = 8.0;
const PLATE_RADIUS: f32 = 8.0;
/// `.instructionsContainer { gap: 0.625rem }`.
const INSTRUCTIONS_GAP: f32 = 10.0;
/// `.setupDescription { font-size: 0.8125rem; line-height: 1.25rem }`.
const DESCRIPTION_SIZE: f32 = 13.0;
const DESCRIPTION_LINE: f32 = 20.0;
/// `.secretLabel { font-size: 0.75rem; font-weight: 500; line-height: 1rem }`, `.secretBlock
/// { gap: 0.25rem }`, `.secretRow { gap: 0.5rem }`.
const KEY_LABEL_SIZE: f32 = 12.0;
const KEY_LABEL_LINE: f32 = 16.0;
const KEY_BLOCK_GAP: f32 = 4.0;
const KEY_ROW_GAP: f32 = 8.0;
/// `.secretText { padding: 0.375rem 0.5rem; border-radius: 0.375rem; font-size: 0.75rem;
/// line-height: 1rem }`.
const KEY_PADDING: [f32; 2] = [6.0, 8.0];
const KEY_RADIUS: f32 = 6.0;
const KEY_SIZE: f32 = 12.0;
const KEY_LINE: f32 = 16.0;
/// `Button square compact`: 2 rem; `.buttonIcon { 1rem }`.
const COPY_BUTTON: f32 = 32.0;
const COPY_ICON: f32 = 16.0;
/// The field's footer under the input (`.inputContainer { gap: 0.375rem }`).
const FOOTER_GAP: f32 = 6.0;

/// What the user did in the modals. `Debug` never prints the code.
#[derive(Clone, PartialEq, Eq)]
pub enum Message {
    /// The code field's new text.
    Input(String),
    /// "Continue", or Enter in the field.
    Submit,
    /// The copy button next to the setup key.
    CopyKey,
    /// "Cancel", the X, Escape, the backdrop.
    Close,
}

impl fmt::Debug for Message {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Input(_) => f.write_str("Input(..)"),
            Self::Submit => f.write_str("Submit"),
            Self::CopyKey => f.write_str("CopyKey"),
            Self::Close => f.write_str("Close"),
        }
    }
}

/// What the open modal shows. Holds the `otpauth` text and the code: `Debug` is the name.
#[derive(Clone)]
pub struct TotpView {
    /// `Some`: the set-up modal, with the `otpauth` text once the runtime answered.
    pub setup: Option<Option<SecretString>>,
    /// The code typed.
    pub code: SecretString,
    pub error: Option<String>,
    pub submitting: bool,
}

impl fmt::Debug for TotpView {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str("TotpView")
    }
}

/// The open authenticator modal, with what the screen holds of it; `None` when neither is
/// open.
#[must_use]
pub fn model(app: &App, state: &State) -> Option<TotpView> {
    let (setup, form) = match app.user_settings.security.totp.as_ref()? {
        TotpModal::Setup(setup) => (Some(setup.otpauth().cloned()), &setup.form),
        TotpModal::Disable(form) => (None, form),
    };
    Some(TotpView {
        setup,
        code: SecretString::from(state.code().to_owned()),
        error: form.error.clone(),
        submitting: form.submitting,
    })
}

/// The setup key of an `otpauth` text in groups of four, as people type it into an app.
#[must_use]
pub fn grouped(key: &str) -> String {
    key.chars()
        .collect::<Vec<_>>()
        .chunks(4)
        .map(|group| group.iter().collect::<String>())
        .collect::<Vec<_>>()
        .join(" ")
}

/// What the set-up field keeps of `typed`: its first six digits.
#[must_use]
pub fn six_digits(typed: &str) -> String {
    typed
        .chars()
        .filter(char::is_ascii_digit)
        .take(DIGITS)
        .collect()
}

/// Turns a message into what the shell has to do.
pub fn update(state: &mut State, message: Message, app: &App) -> Outcome {
    let open = match app.user_settings.security.totp.as_ref() {
        Some(TotpModal::Setup(setup)) => Some((true, setup.otpauth())),
        Some(TotpModal::Disable(_)) => Some((false, None)),
        None => None,
    };
    let Some((is_setup, otpauth)) = open else {
        state.code = None;
        return Outcome::None;
    };
    match message {
        Message::Input(typed) => {
            let kept = if is_setup { six_digits(&typed) } else { typed };
            state.code = Some((is_setup, SecretString::from(kept)));
            Outcome::None
        }
        Message::Submit => Outcome::Action(security(SecurityAction::SubmitTotpCode(Typed::new(
            state.code(),
        )))),
        // Only on the press: nothing reaches the clipboard otherwise (spec §13.1).
        Message::CopyKey => otpauth
            .and_then(|otpauth| setup_key(otpauth.expose_secret()).map(str::to_owned))
            .map_or(Outcome::None, Outcome::Copy),
        Message::Close => {
            state.code = None;
            Outcome::Action(security(SecurityAction::CloseTotp))
        }
    }
}

fn security(action: SecurityAction) -> flaxative_core::UserAction {
    flaxative_core::UserAction::Settings(flaxative_core::settings::SettingsAction::Security(action))
}

/// The card of the open modal.
pub fn view<'a>(model: &TotpView) -> Element<'a, Message> {
    let (title, helper) = match model.setup {
        Some(_) => (SET_UP_AUTHENTICATOR_APP, ENABLE_HELPER),
        None => (REMOVE_AUTHENTICATOR_APP, DISABLE_HELPER),
    };
    let ready = !matches!(model.setup, Some(None));
    let mut input = text_input::input("", model.code.expose_secret()).id(CODE_ID);
    if !model.submitting {
        input = input.on_input(Message::Input);
        if ready {
            input = input.on_submit(Message::Submit);
        }
    }
    let field = Column::new()
        .push(text_input::field(t(CODE), input, model.error.clone()))
        .push(modal::description(t(helper).to_owned()))
        .spacing(FOOTER_GAP);
    let mut content = Column::new().spacing(CONTENT_GAP);
    if let Some(otpauth) = &model.setup {
        content = content.push(code_box(otpauth.as_ref()));
    }
    content = content.push(field);
    let cancel = buttons::secondary(t(CANCEL))
        .width(Length::Shrink)
        .on_press(Message::Close);
    let submit = submit_button(
        t(CONTINUE),
        Kind::Primary,
        model.submitting,
        ready.then_some(Message::Submit),
    );
    modal::card(
        t(title),
        Some(Message::Close),
        content.into(),
        vec![cancel.into(), submit],
        modal::SMALL,
    )
}

/// `.qrContainer`: the code on its white plate (the spinner until the runtime answered),
/// the description, the setup key with its copy button.
fn code_box<'a>(otpauth: Option<&SecretString>) -> Element<'a, Message> {
    let text_of = otpauth.map(|otpauth| otpauth.expose_secret().to_owned());
    let code: Element<'a, Message> = match text_of.as_deref().and_then(qr::qr) {
        Some(code) => container(code)
            .padding(PLATE_PADDING)
            .style(|_: &Theme| container::Style {
                // The plate is white in every theme, as the code is (see `widgets::qr`).
                background: Some(iced::Color::WHITE.into()),
                border: border::rounded(PLATE_RADIUS),
                ..container::Style::default()
            })
            .into(),
        None => container(crate::screens::entity_settings::invite_list::spinner())
            .center(qr::Qr::SIDE + 2.0 * PLATE_PADDING)
            .into(),
    };
    let mut instructions = Column::new().spacing(INSTRUCTIONS_GAP).push(
        text(t(SCAN_THE_QR_CODE))
            .size(DESCRIPTION_SIZE)
            .line_height(LineHeight::Absolute(Pixels(DESCRIPTION_LINE)))
            .style(|theme: &Theme| text::Style {
                color: Some(theme.colors().text_primary_muted),
            }),
    );
    if let Some(key) = text_of.as_deref().and_then(setup_key) {
        instructions = instructions.push(key_block(&grouped(key)));
    }
    container(
        row![code, container(instructions).center_y(Fill).width(Fill)]
            .spacing(BOX_GAP)
            .align_y(Center)
            .height(Length::Shrink),
    )
    .padding(BOX_PADDING)
    .width(Fill)
    .style(|theme: &Theme| {
        let colors = theme.colors();
        container::Style {
            background: Some(colors.background_secondary.into()),
            border: border::rounded(BOX_RADIUS)
                .width(1.0)
                .color(colors.background_modifier_accent),
            ..container::Style::default()
        }
    })
    .into()
}

/// `.secretBlock`: "Setup key" over the key and its copy button.
fn key_block<'a>(grouped_key: &str) -> Element<'a, Message> {
    let key = container(
        text(grouped_key.to_owned())
            .size(KEY_SIZE)
            .line_height(LineHeight::Absolute(Pixels(KEY_LINE)))
            .font(FONT_MONO)
            .style(palette::text::default),
    )
    .padding(KEY_PADDING)
    .width(Fill)
    .style(|theme: &Theme| container::Style {
        background: Some(theme.colors().background_primary.into()),
        border: border::rounded(KEY_RADIUS),
        ..container::Style::default()
    });
    let copy = button(
        container(
            svg(icons::svg(IconName::ClipboardFill))
                .width(COPY_ICON)
                .height(COPY_ICON)
                .style(palette::svg::icon),
        )
        .center(Fill),
    )
    .width(COPY_BUTTON)
    .height(COPY_BUTTON)
    .padding(0)
    .style(palette::button::secondary)
    .on_press(Message::CopyKey);
    column![
        text(t(SETUP_KEY))
            .size(KEY_LABEL_SIZE)
            .line_height(LineHeight::Absolute(Pixels(KEY_LABEL_LINE)))
            .font(FONT_SANS_MEDIUM)
            .style(|theme: &Theme| text::Style {
                color: Some(theme.colors().text_primary_muted),
            }),
        row![key, copy].spacing(KEY_ROW_GAP).align_y(Center),
    ]
    .spacing(KEY_BLOCK_GAP)
    .into()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_key_is_grouped_by_four() {
        assert_eq!(grouped("EXAMPLETOTPSECRET"), "EXAM PLET OTPS ECRE T");
        assert_eq!(grouped(""), "");
    }

    #[test]
    fn the_set_up_field_keeps_six_digits() {
        assert_eq!(six_digits("12a 3456789"), "123456");
        assert_eq!(six_digits("12 34"), "1234");
    }
}
