//! Why files were not added to the tray (Text chat spec §3.3, §9.2): the store's
//! `chat.uploads.refusal` as the original's alert (`GenericErrorModal`, a `ConfirmModal`
//! without actions): a [`modal`](crate::widgets::modal) with the title, its close X and the
//! text. Its `DismissFooter` ("Close") shows only in the mobile layout.
//!
//! - `TooLarge`: `FileSizeTooLargeModal.tsx` ("File size too large"). The store does not say
//!   how many files were too large, so the text is the one for an unknown count; the
//!   Plutonium upsell variant is not built (the native client sells nothing, spec §15), so
//!   the instance-administrator sentence follows, as when premium features are hidden.
//! - `TooMany`: `TooManyAttachmentsModal.tsx` ("Whoa, this is heavy").
//! - `NoPermission`: `AttachmentPermissionDeniedModal.tsx` ("Can't upload files here").
//!
//! The X, a click beside it and Escape send `UserAction::DismissUploadRefusal`.

use flaxative_core::chat::UploadRefusal;
use flaxative_core::{App, UserAction};
use flaxative_i18n::{msg, t, tf};

use crate::Element;
use crate::widgets::message_content::file_card::format_size;
use crate::widgets::modal;

/// What the alert says.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ErrorModal {
    pub title: String,
    pub description: String,
}

/// What the user did in the alert.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Message {
    /// The X, the backdrop or Escape.
    Close,
}

/// The alert of `refusal`.
#[must_use]
pub fn for_refusal(refusal: UploadRefusal) -> ErrorModal {
    match refusal {
        UploadRefusal::TooLarge { max } => ErrorModal {
            title: t(msg!("File size too large")).to_owned(),
            description: tf!(
                msg!(
                    "One or more files you're trying to upload exceed the maximum size limit of \
                     {maxSizeFormatted} per file. This limit is configured by your instance \
                     administrator."
                ),
                maxSizeFormatted = format_size(max)
            ),
        },
        UploadRefusal::TooMany { max } => ErrorModal {
            title: t(msg!("Whoa, this is heavy")).to_owned(),
            description: tf!(
                msg!(
                    "{count, plural, one {You can only upload # file at a time. Try again with \
                     fewer files.} other {You can only upload # files at a time. Try again with \
                     fewer files.}}"
                ),
                count = max
            ),
        },
        UploadRefusal::NoPermission => ErrorModal {
            title: t(msg!("Can't upload files here")).to_owned(),
            description: t(msg!("You can't attach files in this channel.")).to_owned(),
        },
    }
}

/// The alert the store asks for, if any.
#[must_use]
pub fn model(app: &App) -> Option<ErrorModal> {
    app.chat.uploads.refusal.map(for_refusal)
}

/// What the store has to hear of `message`.
#[must_use]
pub fn update(message: Message) -> Vec<UserAction> {
    match message {
        Message::Close => vec![UserAction::DismissUploadRefusal],
    }
}

/// `base` with the alert over it.
pub fn over<'a, M: Clone + 'a>(
    base: Element<'a, M>,
    model: &ErrorModal,
    wrap: impl Fn(Message) -> M + 'a,
) -> Element<'a, M> {
    let close = wrap(Message::Close);
    let card = modal::card(
        &model.title,
        Some(close.clone()),
        modal::description(model.description.clone()),
        Vec::new(),
        modal::SMALL,
    );
    modal::over(base, card, close)
}
