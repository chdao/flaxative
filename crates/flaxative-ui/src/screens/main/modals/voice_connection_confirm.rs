//! "Voice connection confirmation" (#1539;
//! `fork:fluxer_app/src/features/voice/components/alerts/VoiceConnectionConfirmModal.tsx`):
//! the user joins a voice channel they are in on another device.
//!
//! ```text
//! | Voice connection confirmation           X |
//! | You're already connected to this voice    |
//! | channel from 1 other device. What would   |
//! | you like to do?                           |
//! | [        Switch to this device          ] |
//! | [  Just join (keep other connections)   ] |
//! | [  Do nothing, I don't want to join     ] |
//! ```
//!
//! `Modal.Root size="small"`, `Modal.Header` with its X, the text in `Modal.Content`, and
//! `Modal.Footer stretchButtons`: the buttons one under the other, as wide as the card, the
//! primary one on top. At the channel's connection limit "Just join" is left out. The store
//! asks for it ([`connection_confirm`](flaxative_core::voice::connection_confirm)) and does what
//! the answer says (`UserAction::ConfirmVoiceConnection`); the X, a click beside the card and
//! Escape are "Do nothing".

use flaxative_core::voice::confirm::{CANCEL, JUST_JOIN, SWITCH_DEVICE};
use flaxative_core::voice::{ConnectionConfirmModal, VoiceConnectionChoice, connection_confirm};
use flaxative_core::{App, UserAction};
use flaxative_i18n::t;
use iced::Pixels;
use iced::widget::text::LineHeight;

use crate::Element;
use crate::theme::Theme;
use crate::widgets::{button, modal};

/// `Modal.Content`'s text: the page's 16 px in `--text-primary`.
const TEXT_SIZE: f32 = 16.0;
const TEXT_LINE: f32 = 22.0;

/// What the user did in the modal.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Message {
    /// "Switch to this device".
    Switch,
    /// "Just join (keep other connections)".
    JustJoin,
    /// "Do nothing, I don't want to join", the X, the backdrop or Escape.
    Cancel,
}

/// The modal the store asks for, if any.
#[must_use]
pub fn model(app: &App) -> Option<ConnectionConfirmModal> {
    connection_confirm(app)
}

/// What the store has to hear of `message`.
#[must_use]
pub fn update(message: Message) -> UserAction {
    UserAction::ConfirmVoiceConnection(match message {
        Message::Switch => VoiceConnectionChoice::SwitchDevice,
        Message::JustJoin => VoiceConnectionChoice::JustJoin,
        Message::Cancel => VoiceConnectionChoice::Cancel,
    })
}

/// The buttons, top to bottom: their labels and what each sends.
#[must_use]
pub fn buttons(model: &ConnectionConfirmModal) -> Vec<(&'static str, Message)> {
    let mut buttons = vec![(t(SWITCH_DEVICE), Message::Switch)];
    if model.just_join {
        buttons.push((t(JUST_JOIN), Message::JustJoin));
    }
    buttons.push((t(CANCEL), Message::Cancel));
    buttons
}

/// `base` with the modal over it; `wrap` makes the screen's message of the modal's.
pub fn over<'a, M: Clone + 'a>(
    base: Element<'a, M>,
    model: &ConnectionConfirmModal,
    wrap: impl Fn(Message) -> M + 'a,
) -> Element<'a, M> {
    let cancel = wrap(Message::Cancel);
    let footer = buttons(model)
        .into_iter()
        .map(|(label, message)| {
            let button = if message == Message::Switch {
                button::primary(label)
            } else {
                button::secondary(label)
            };
            button.on_press(wrap(message))
        })
        .collect();
    let text = iced::widget::text(model.body.clone())
        .size(TEXT_SIZE)
        .line_height(LineHeight::Absolute(Pixels(TEXT_LINE)))
        .style(|theme: &Theme| iced::widget::text::Style {
            color: Some(theme.colors().text_primary),
        });
    let card = modal::card_stacked(
        model.title,
        Some(cancel.clone()),
        text.into(),
        footer,
        modal::SMALL,
    );
    modal::over(base, card, cancel)
}
