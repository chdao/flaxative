//! "Backup codes" (Settings spec §8.5, row 31): `fork:fluxer_app/src/features/auth/components/
//! modals/BackupCodesModal.{tsx,module.css}` and its "Regenerate backup codes" confirm
//! (`BackupCodesRegenerateModal.tsx`).
//!
//! The codes are the store's (`BackupCodesModal::codes`) while the modal is open: shown once
//! after turning the authenticator app on, and again on "View codes" (after the identity
//! check). Two columns of codes, a used one struck through and ticked; "Copy" puts every
//! code on the clipboard, one per line, and only on the press; "Regenerate" asks first. The
//! original's "Download" is not offered: the codes are never written to disk (spec §13.1).
//! Closing the modal drops the codes.

use std::fmt;

use flaxative_core::App;
use flaxative_core::settings::security::SecurityAction;
use flaxative_i18n::{msg, t};
use iced::widget::text::{LineHeight, Span};
use iced::widget::{Column, Row, column, container, rich_text, row, space, svg};
use iced::{Center, Color, Fill, Padding, Pixels, border};
use secrecy::ExposeSecret;

use super::Outcome;
use super::security::{CONTINUE, Kind, SMALL_BUTTON, confirm_card, small_button};
use crate::Element;
use crate::theme::fonts::FONT_MONO;
use crate::theme::icons::{self, IconName};
use crate::theme::{Theme, palette};
use crate::widgets::modal;

/// `BACKUP_CODES_DESCRIPTOR` (`BackupCodesModal.tsx:20`).
pub const BACKUP_CODES: &str = msg!("Backup codes");
/// `BackupCodesModal.tsx:38`.
pub const USE_THESE_CODES: &str =
    msg!("Use these codes to sign in if you lose your authenticator app or passkey.");
/// `BackupCodesModal.tsx:41`.
pub const SAVE_THEM_NOW: &str =
    msg!("We recommend saving these codes now so that you don't get locked out of your account.");
/// `BackupCodesModal.tsx:94`.
pub const COPY: &str = msg!("Copy");
/// `BackupCodesModal.tsx:113`.
pub const REGENERATE: &str = msg!("Regenerate");
/// `REGENERATE_BACKUP_CODES_DESCRIPTOR` (`BackupCodesRegenerateModal.tsx:24`).
pub const REGENERATE_BACKUP_CODES: &str = msg!("Regenerate backup codes");
/// `BackupCodesRegenerateModal.tsx:89`.
pub const REGENERATE_WARNING: &str =
    msg!("This will invalidate your existing backup codes and generate new ones.");

/// `.codesGrid { margin: 1rem 0; gap: 0.75rem }` (two columns from 640 px).
const GRID_GAP: f32 = 12.0;
const GRID_MARGIN: f32 = 16.0;
/// `.codeItem { gap: 0.625rem; border-radius: 0.375rem; padding: 0.5rem 0.75rem }`.
const ITEM_GAP: f32 = 10.0;
const ITEM_RADIUS: f32 = 6.0;
const ITEM_PADDING: [f32; 2] = [8.0, 12.0];
/// `.codeItemConsumed { opacity: 0.5 }`.
const CONSUMED_ALPHA: f32 = 0.5;
/// `.checkbox { height: 1rem; width: 1rem; border-radius: 0.25rem }`, `.checkIcon
/// { 0.625rem }`.
const CHECK_BOX: f32 = 16.0;
const CHECK_RADIUS: f32 = 4.0;
const CHECK_ICON: f32 = 10.0;
/// `.code { font-size: 0.875rem }`.
const CODE_SIZE: f32 = 14.0;
const CODE_LINE: f32 = 20.0;
/// `.buttonRow { gap: 0.5rem }`; `.buttonIcon`.
const BUTTON_GAP: f32 = 8.0;
const BUTTON_ICON: f32 = 16.0;
/// `Modal.ContentLayout { gap: 1rem }`, less the grid's own margin.
const CONTENT_GAP: f32 = 8.0;

/// What the user did in the modal or its confirm.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Message {
    /// "Copy": every code, one per line.
    Copy,
    /// "Regenerate": asks first.
    Regenerate,
    /// "Continue" in the confirm.
    ConfirmRegenerate,
    /// "Cancel" in the confirm.
    CancelRegenerate,
    /// The X, Escape, the backdrop.
    Close,
}

/// One code as shown. `Debug` is the name only.
#[derive(Clone, PartialEq, Eq)]
pub struct CodeRow {
    pub code: String,
    /// Used once already: struck through and ticked.
    pub consumed: bool,
}

impl fmt::Debug for CodeRow {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str("CodeRow")
    }
}

/// What the modal shows.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct CodesView {
    pub codes: Vec<CodeRow>,
    /// "Regenerate backup codes" is asking.
    pub regenerate_confirm: bool,
    /// The regeneration is on its way.
    pub pending: bool,
}

/// The open modal; `None` when the store shows no codes.
#[must_use]
pub fn model(app: &App) -> Option<CodesView> {
    let security = &app.user_settings.security;
    let modal = security.backup_codes.as_ref()?;
    Some(CodesView {
        codes: modal
            .codes()
            .backup_codes
            .iter()
            .map(|code| CodeRow {
                code: code.code.expose_secret().to_owned(),
                consumed: code.consumed,
            })
            .collect(),
        regenerate_confirm: modal.regenerate_confirm,
        pending: security.backup_codes_pending == Some(true),
    })
}

fn security(action: SecurityAction) -> Outcome {
    Outcome::Action(flaxative_core::UserAction::Settings(
        flaxative_core::settings::SettingsAction::Security(action),
    ))
}

/// Turns a message into what the shell has to do.
pub fn update(message: Message, app: &App) -> Outcome {
    match message {
        // `backupCodes.map(({code}) => code).join('\n')`, on the press only.
        Message::Copy => model(app).map_or(Outcome::None, |codes| {
            Outcome::CopySecret(
                codes
                    .codes
                    .iter()
                    .map(|row| row.code.as_str())
                    .collect::<Vec<_>>()
                    .join("\n")
                    .into(),
            )
        }),
        Message::Regenerate => security(SecurityAction::RegenerateBackupCodes),
        Message::ConfirmRegenerate => security(SecurityAction::ConfirmRegenerateBackupCodes),
        Message::CancelRegenerate => security(SecurityAction::CancelRegenerateBackupCodes),
        Message::Close => security(SecurityAction::CloseBackupCodes),
    }
}

/// The modal's card.
pub fn view<'a>(model: &CodesView) -> Element<'a, Message> {
    let mut grid = Column::new().spacing(GRID_GAP);
    for pair in model.codes.chunks(2) {
        let mut line = Row::new().spacing(GRID_GAP);
        for code in pair {
            line = line.push(code_item(code));
        }
        if pair.len() == 1 {
            line = line.push(space().width(Fill));
        }
        grid = grid.push(line);
    }
    let copy = iced::widget::button(
        row![
            svg(icons::svg(IconName::ClipboardFill))
                .width(BUTTON_ICON)
                .height(BUTTON_ICON)
                .style(palette::svg::icon),
            iced::widget::text(t(COPY))
                .size(13.0)
                .font(crate::theme::fonts::FONT_SANS_SEMIBOLD),
        ]
        .spacing(6.0)
        .align_y(Center),
    )
    .height(SMALL_BUTTON)
    .padding([7.0, 10.0])
    .style(palette::button::secondary)
    .on_press(Message::Copy);
    let buttons = row![
        copy,
        small_button(t(REGENERATE), Kind::Danger, Some(Message::Regenerate)),
    ]
    .spacing(BUTTON_GAP)
    .align_y(Center);
    let buttons = column![
        buttons,
        iced::widget::text(t(crate::files::SECRET_CLEARED_NOTE))
            .size(12.0)
            .style(palette::text::muted),
    ]
    .spacing(6.0);
    let content = Column::new()
        .spacing(CONTENT_GAP)
        .push(modal::description(t(USE_THESE_CODES).to_owned()))
        .push(modal::description(t(SAVE_THEM_NOW).to_owned()))
        .push(container(grid).padding(Padding {
            top: GRID_MARGIN - CONTENT_GAP,
            bottom: GRID_MARGIN - CONTENT_GAP,
            ..Padding::ZERO
        }))
        .push(buttons);
    modal::card(
        t(BACKUP_CODES),
        Some(Message::Close),
        content.into(),
        Vec::new(),
        modal::SMALL,
    )
}

/// `.codeItem`: the tick box, then the code.
fn code_item<'a>(code: &CodeRow) -> Element<'a, Message> {
    let consumed = code.consumed;
    let fade = move |color: Color| {
        if consumed {
            color.scale_alpha(CONSUMED_ALPHA)
        } else {
            color
        }
    };
    let tick: Element<'a, Message> = if consumed {
        svg(icons::svg(IconName::Check))
            .width(CHECK_ICON)
            .height(CHECK_ICON)
            .style(move |theme: &Theme, _| svg::Style {
                color: Some(fade(theme.colors().brand_primary_fill)),
            })
            .into()
    } else {
        space().into()
    };
    let check = container(tick)
        .center(CHECK_BOX)
        .style(move |theme: &Theme| {
            let colors = theme.colors();
            if consumed {
                container::Style {
                    background: Some(fade(colors.brand_primary).into()),
                    border: border::rounded(CHECK_RADIUS),
                    ..container::Style::default()
                }
            } else {
                container::Style {
                    border: border::rounded(CHECK_RADIUS)
                        .width(1.0)
                        .color(colors.background_modifier_accent),
                    ..container::Style::default()
                }
            }
        });
    let label = rich_text([Span::<'a, ()>::new(code.code.clone()).strikethrough(consumed)])
        .size(CODE_SIZE)
        .line_height(LineHeight::Absolute(Pixels(CODE_LINE)))
        .font(FONT_MONO)
        .style(move |theme: &Theme| iced::widget::text::Style {
            color: Some(fade(theme.colors().text_primary)),
        });
    container(row![check, label].spacing(ITEM_GAP).align_y(Center))
        .padding(ITEM_PADDING)
        .width(Fill)
        .style(move |theme: &Theme| container::Style {
            border: border::rounded(ITEM_RADIUS)
                .width(1.0)
                .color(fade(theme.colors().background_modifier_accent)),
            ..container::Style::default()
        })
        .into()
}

/// "Regenerate backup codes": the warning, "Cancel" and "Continue", which spins while the
/// new codes are on their way.
pub fn regenerate_view<'a>(pending: bool) -> Element<'a, Message> {
    confirm_card(
        t(REGENERATE_BACKUP_CODES),
        t(REGENERATE_WARNING).to_owned(),
        (t(CONTINUE), Kind::Primary),
        pending,
        (Message::ConfirmRegenerate, Message::CancelRegenerate),
    )
}
