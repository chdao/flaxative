//! "Transfer community ownership" (Server administration 33; spec §3.9):
//! `fork:fluxer_app/src/features/guild/components/modals/TransferOwnershipModal.{tsx,module.css}`,
//! opened from a member's menu ("Transfer ownership", the owner only).
//!
//! The store says whether it is open and its texts ([`flaxative_core::admin::guild::transfer_model`]).
//! As the original: a small modal, the warning box (`.warningBox`: a 1 px
//! `--background-header-secondary` border, 6 px corners, 16 px padding) around "You are
//! about to transfer ownership of this community to **{name}**. This action is
//! **irreversible** and you will lose all owner privileges.", "Cancel" and the red "Transfer
//! ownership", both disabled while the request is on its way (or held by the identity check,
//! which then opens over it). "Transfer ownership" is the original's only confirmation: it
//! sends `MemberAction::Transfer { confirmed: true }`. A refused transfer's alert ("Failed to
//! transfer ownership", `GroupOwnershipTransferFailedModal.tsx`) opens over the modal, which
//! stays, as the original pushes it on top.

use flaxative_core::admin::guild::{self, TransferModel};
use flaxative_core::admin::{AdminAction, MemberAction};
use flaxative_core::{App, UserAction};
use flaxative_i18n::{msg, t};
use iced::widget::text::LineHeight;
use iced::widget::{container, rich_text, span, text};
use iced::{Fill, Pixels, border};

use crate::Element;
use crate::screens::main::message_actions::{self, confirm};
use crate::theme::fonts::FONT_SANS_SEMIBOLD;
use crate::theme::{Theme, palette};
use crate::widgets::{button, modal};

/// The bold word of the warning (`<strong>irreversible</strong>`).
pub const IRREVERSIBLE: &str = msg!("irreversible");

/// `.warningBox { border-radius: 0.375rem; padding: 1rem }`.
const WARNING_RADIUS: f32 = 6.0;
const WARNING_PADDING: f32 = 16.0;

/// What the user did in the modal or in the alert over it.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Message {
    /// "Transfer ownership".
    Transfer,
    /// "Cancel", the header's X, Escape, the backdrop.
    Close,
    /// The store's confirm or alert over the modal.
    Confirm(confirm::Message),
}

/// The modal, while the store has it open.
#[must_use]
pub fn model(app: &App) -> Option<TransferModel> {
    guild::transfer_model(app)
}

/// Applies `message` and says what the store is told: nothing while the request is out.
pub fn update(message: Message, app: &App) -> Vec<UserAction> {
    if let Message::Confirm(message) = message {
        return confirm::update(&mut message_actions::State::default(), message, app);
    }
    let Some(shown) = model(app) else {
        return Vec::new();
    };
    if shown.transferring {
        return Vec::new();
    }
    vec![UserAction::Admin(match message {
        Message::Transfer => AdminAction::Member(MemberAction::Transfer { confirmed: true }),
        Message::Close | Message::Confirm(_) => AdminAction::CloseModal,
    })]
}

/// `base` with the modal over it while the store has it open, and over that the store's
/// confirm or alert (a refused transfer's). The screens under it leave that alert to it, so
/// it is drawn once. Escape closes the top layer through its backdrop's key handler.
pub fn over<'a, M: Clone + 'a>(
    base: Element<'a, M>,
    app: &App,
    wrap: impl Fn(Message) -> M + Clone + 'a,
) -> Element<'a, M> {
    // Two layers, each a stack open or not (#552).
    let Some(shown) = model(app) else {
        return crate::widgets::covered::alone(crate::widgets::covered::alone(base));
    };
    let screen = modal::over(base, view(&shown).map(wrap.clone()), wrap(Message::Close));
    match confirm::model(app, &message_actions::State::default()) {
        Some(alert) => confirm::over(screen, &alert, None, move |message| {
            wrap(Message::Confirm(message))
        }),
        None => crate::widgets::covered::alone(screen),
    }
}

/// The card: `Modal.Root size="small"`, the warning box, "Cancel" and "Transfer ownership".
pub fn view<'a>(model: &TransferModel) -> Element<'a, Message> {
    let warning = container(warning_text(&model.body, &model.name))
        .width(Fill)
        .padding(WARNING_PADDING)
        .style(|theme: &Theme| container::Style {
            border: border::rounded(WARNING_RADIUS)
                .width(1)
                .color(theme.colors().background_header_secondary),
            ..container::Style::default()
        });
    let cancel = button::secondary(model.cancel);
    let transfer = button::secondary(model.confirm)
        .style(palette::button::danger)
        .width(iced::Length::Shrink);
    let footer = if model.transferring {
        vec![cancel.into(), transfer.into()]
    } else {
        vec![
            cancel.on_press(Message::Close).into(),
            transfer.on_press(Message::Transfer).into(),
        ]
    };
    modal::card(
        model.title,
        Some(Message::Close),
        warning.into(),
        footer,
        modal::SMALL,
    )
}

/// The parts of the warning, each with whether it is bold: `name` and "irreversible"
/// (`<strong>`).
#[must_use]
pub fn warning_parts(body: &str, name: &str) -> Vec<(String, bool)> {
    let mut parts = Vec::new();
    let mut rest = body;
    for bold in [name, t(IRREVERSIBLE)] {
        if bold.is_empty() {
            continue;
        }
        if let Some((before, after)) = rest.split_once(bold) {
            parts.push((before.to_owned(), false));
            parts.push((bold.to_owned(), true));
            rest = after;
        }
    }
    parts.push((rest.to_owned(), false));
    parts.retain(|(part, _)| !part.is_empty());
    parts
}

/// The warning in `Modal.Description`'s look, `name` and "irreversible" in bold
/// (`<strong>`, 600).
fn warning_text<'a>(body: &str, name: &str) -> Element<'a, Message> {
    let spans: Vec<_> = warning_parts(body, name)
        .into_iter()
        .map(|(part, bold)| {
            let piece = span(part);
            if bold {
                piece.font(FONT_SANS_SEMIBOLD)
            } else {
                piece
            }
        })
        .collect();
    let rich: iced::widget::text::Rich<'a, (), Message, Theme> = rich_text(spans)
        .size(modal::DESCRIPTION_SIZE)
        .line_height(LineHeight::Absolute(Pixels(modal::DESCRIPTION_LINE)))
        .style(|theme: &Theme| text::Style {
            color: Some(theme.colors().text_primary_muted),
        });
    rich.into()
}
