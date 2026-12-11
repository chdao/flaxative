//! "Hide your own camera?" (Camera spec §10.3, row 41;
//! `fork:fluxer_app/src/features/voice/components/modals/HideOwnCameraConfirmModal.{tsx,module.css}`):
//! asked when "Show my own camera" of the call's "More options" is turned off, unless "Don't
//! ask me again" was ticked before.
//!
//! ```text
//! | Hide your own camera?                      |
//! | Turning this off only hides your camera    |
//! | from your own view. Others in the call can |
//! | still see your camera feed.                |
//! | [ ] Don't ask me again                     |
//! |                          [Cancel] [Hide]   |
//! ```
//!
//! "Hide" stores "Show my own camera" off, and with the box ticked also the skip flag
//! (`VideoSettings::skip_hide_own_camera_confirm`, stored on this machine: spec §16 D7).
//! "Cancel", a click beside the card and Escape change nothing. The box is view state
//! ([`State`]) and starts unticked every time the modal opens.

use flaxative_core::UserAction;
use flaxative_core::voice::VoiceSettingChange;
use flaxative_i18n::{msg, t};
use iced::widget::text::LineHeight;
use iced::widget::{button as iced_button, checkbox, column, row, text};
use iced::{Center, Pixels};

use crate::Element;
use crate::theme::{Theme, palette};
use crate::widgets::{button, modal};

/// The title (`<Trans>Hide your own camera?</Trans>`).
pub const TITLE: &str = msg!("Hide your own camera?");
/// `Modal.Description`.
pub const DESCRIPTION: &str = msg!(
    "Turning this off only hides your camera from your own view. \
                               Others in the call can still see your camera feed."
);
/// The checkbox's label (`<Trans>Don't ask me again</Trans>`).
pub const DONT_ASK: &str = msg!("Don't ask me again");
/// `CANCEL_DESCRIPTOR`.
pub const CANCEL: &str = msg!("Cancel");
/// `HIDE_DESCRIPTOR`.
pub const HIDE: &str = msg!("Hide");

/// `.checkboxContainer { gap: 0.5rem }`, `.checkboxLabel { font-size: 0.875rem }`, the
/// small checkbox.
const CHECKBOX_GAP: f32 = 8.0;
const LABEL_SIZE: f32 = 14.0;
const LABEL_LINE: f32 = 20.0;
const CHECKBOX_SIZE: f32 = 16.0;
/// `.contentLayout`'s gap between the description and the checkbox.
const CONTENT_GAP: f32 = 16.0;

/// The open modal: whether "Don't ask me again" is ticked.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct State {
    pub dont_ask: bool,
}

/// What the user did in the modal.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Message {
    /// "Don't ask me again" ticked or unticked.
    DontAsk(bool),
    /// "Cancel", a click beside the card, Escape.
    Cancel,
    /// "Hide".
    Hide,
}

/// Applies `message` to the open modal (`None` once it closed) and says what the store has
/// to hear.
pub fn update(modal: &mut Option<State>, message: Message) -> Vec<UserAction> {
    let Some(state) = modal.as_mut() else {
        return Vec::new();
    };
    match message {
        Message::DontAsk(ticked) => {
            state.dont_ask = ticked;
            Vec::new()
        }
        Message::Cancel => {
            *modal = None;
            Vec::new()
        }
        Message::Hide => {
            let skip = state.dont_ask;
            *modal = None;
            let mut actions = Vec::new();
            if skip {
                actions.push(UserAction::SetVoiceSetting(
                    VoiceSettingChange::SkipHideOwnCameraConfirm(true),
                ));
            }
            actions.push(UserAction::SetVoiceSetting(
                VoiceSettingChange::ShowMyOwnCamera(false),
            ));
            actions
        }
    }
}

/// `base` with the modal of `state` over it.
pub fn over<'a, M: Clone + 'a>(
    base: Element<'a, M>,
    state: &State,
    wrap: impl Fn(Message) -> M + Clone + 'a,
) -> Element<'a, M> {
    let cancel = wrap(Message::Cancel);
    let card = modal::card(
        t(TITLE),
        None,
        view(*state).map(wrap.clone()),
        vec![
            button::secondary(t(CANCEL)).on_press(cancel.clone()).into(),
            button::primary(t(HIDE))
                .width(iced::Shrink)
                .on_press(wrap(Message::Hide))
                .into(),
        ],
        modal::SMALL,
    );
    modal::over(base, card, cancel)
}

/// The description and the checkbox.
fn view<'a>(state: State) -> Element<'a, Message> {
    let ticked = state.dont_ask;
    let dont_ask = row![
        checkbox(ticked)
            .on_toggle(Message::DontAsk)
            .size(CHECKBOX_SIZE)
            .style(palette::checkbox::default),
        iced_button(
            text(t(DONT_ASK))
                .size(LABEL_SIZE)
                .line_height(LineHeight::Absolute(Pixels(LABEL_LINE)))
        )
        .padding(0)
        .on_press(Message::DontAsk(!ticked))
        .style(|theme: &Theme, _| iced_button::Style {
            text_color: theme.colors().text_primary,
            ..iced_button::Style::default()
        }),
    ]
    .spacing(CHECKBOX_GAP)
    .align_y(Center);
    column![modal::description(t(DESCRIPTION).to_owned()), dont_ask]
        .spacing(CONTENT_GAP)
        .into()
}
