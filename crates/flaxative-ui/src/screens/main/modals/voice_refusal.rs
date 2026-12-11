//! Why a voice join was refused (Daily use spec §3.8): the store's
//! [`voice_refusal`](flaxative_core::voice::voice_refusal) as the original's alert, a
//! `GenericErrorModal` (a `ConfirmModal` without actions) like the
//! [`upload_errors`](super::upload_errors) ones: the title, its close X and the text.
//!
//! - "Voice channel full" (`VoiceChannelFullModal.tsx`): the gateway's
//!   `VOICE_CHANNEL_FULL`, or a channel at its user limit before any request
//!   (`VoiceChannelConnector.tsx:55-63`).
//! - "Something went wrong" with the reason (`MediaEngineFacade.ts:2625-2698`): timed out,
//!   the connection limit, a channel that is gone, the peer-to-peer refusals.
//!
//! `VOICE_PERMISSION_DENIED` shows nothing. The X, a click beside it and Escape send
//! `UserAction::DismissVoiceError`, which also clears a failed connection.
//!
//! [`over`] also draws the moderation failure modals of the
//! [`participant_menu`](super::super::participant_menu), the same alert.

use flaxative_core::voice::{RefusalModal, voice_refusal};
use flaxative_core::{App, UserAction};
use flaxative_i18n::t;

use super::upload_errors::ErrorModal;
use crate::Element;
use crate::widgets::modal;

/// What the user did in the alert.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Message {
    /// The X, the backdrop or Escape.
    Close,
}

/// The alert of `refusal`.
#[must_use]
pub fn for_refusal(refusal: &RefusalModal) -> ErrorModal {
    ErrorModal {
        title: t(refusal.title).to_owned(),
        description: t(refusal.body).to_owned(),
    }
}

/// The alert the store asks for, if any.
#[must_use]
pub fn model(app: &App) -> Option<ErrorModal> {
    voice_refusal(app).as_ref().map(for_refusal)
}

/// What the store has to hear of `message`.
#[must_use]
pub fn update(message: Message) -> Vec<UserAction> {
    match message {
        Message::Close => vec![UserAction::DismissVoiceError],
    }
}

/// `base` with the alert over it; `close` is what its X, the backdrop and Escape send.
pub fn over<'a, M: Clone + 'a>(
    base: Element<'a, M>,
    model: &ErrorModal,
    close: M,
) -> Element<'a, M> {
    let card = modal::card(
        &model.title,
        Some(close.clone()),
        modal::description(model.description.clone()),
        Vec::new(),
        modal::SMALL,
    );
    modal::over(base, card, close)
}
