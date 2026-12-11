//! The recovery kit's modals (Settings plan, Task 15; spec §8.3):
//! `fork:fluxer_app/src/features/auth/components/modals/RecoveryKitModal.{tsx,module.css}`
//! ("Your recovery kit") and the confirm before a new kit
//! (`user/components/modals/tabs/account_security_tab/RecoveryKitSettings.tsx:38-50`).
//!
//! The key exists only in the store's open modal (`RecoveryKitModal::key`): [`view`] reads
//! it to draw its groups of four, and the page's "Copy" reads it on the press; [`model`]
//! never holds it. As the original the modal has no X and closes with "Done" once "I've
//! stored my recovery kit somewhere safe" is ticked (the store refuses otherwise, so Escape
//! and the backdrop do nothing before the tick). "Download PDF" and "Print" are not offered:
//! the kit never becomes a file (spec §13.1).

use flaxative_core::App;
use flaxative_core::settings::account::{
    NEW_KIT_CONFIRM, NEW_KIT_DESCRIPTION, NEW_KIT_TITLE, RecoveryKitModal,
};
use flaxative_i18n::{msg, t};
use iced::widget::text::LineHeight;
use iced::widget::{Column, Row, checkbox, column, container, row, text};
use iced::{Center, Fill, Length, Padding, Pixels, border};
use secrecy::ExposeSecret;

use super::account::{AccountMessage, SMALL_BUTTON_HEIGHT};
use crate::Element;
use crate::theme::fonts::FONT_MONO_BOLD;
use crate::theme::{Theme, palette};
use crate::widgets::{button, modal};

/// `YOUR_RECOVERY_KIT_DESCRIPTOR` (`RecoveryKitModal.tsx:43`).
pub const TITLE: &str = msg!("Your recovery kit");
/// `RECOVERY_KIT_CREATED_DESCRIPTOR` (`RecoveryKitModal.tsx:47-48`).
pub const DESCRIPTION: &str = msg!(
    "If you forget your password, this kit is the only way back into your account. Store it somewhere safe, like a password manager or a printed copy."
);
/// `RECOVERY_KIT_REPLACED_DESCRIPTOR` (`RecoveryKitModal.tsx:51-52`): the new kit replaced
/// an older one ([`RecoveryKitModal::replaced`]).
pub const REPLACED_DESCRIPTION: &str =
    msg!("Your old recovery kit no longer works. Store this new one somewhere safe.");
/// `RECOVERY_KIT_RECOVERED_DESCRIPTOR` (`RecoveryKitModal.tsx:55-56`): the kit an account
/// recovery made (reason `recovered`), shown by the login screen's recovery (#1350).
pub const RECOVERED_DESCRIPTION: &str = msg!(
    "Your password is reset. Your old recovery kit no longer works. Store this new one somewhere safe."
);
/// `RECOVERY_KIT_WARNING_DESCRIPTOR` (`RecoveryKitModal.tsx:60`).
pub const WARNING: &str = msg!("Anyone with this key can reset your password. Never share it.");
/// The "Copy" button (`RecoveryKitModal.tsx:418`).
pub const COPY: &str = msg!("Copy");
/// The tick (`RecoveryKitModal.tsx:440`).
pub const STORED: &str = msg!("I've stored my recovery kit somewhere safe");
/// The footer (`RecoveryKitModal.tsx:448`).
pub const DONE: &str = msg!("Done");
/// The confirm's "Cancel" (`ConfirmModal`).
pub const CANCEL: &str = msg!("Cancel");
/// `RECOVERY_KEY_SEPARATOR` (`packages/constants/src/RecoveryKeyUtils.ts:7`).
const SEPARATOR: char = '-';

/// `Modal.ContentLayout { gap: 1rem }`.
const CONTENT_GAP: f32 = 16.0;
/// `.keyGrid { grid-template-columns: repeat(4, …); gap: 0.5rem 0.75rem; border-radius:
/// 0.5rem; padding: 1rem }`.
const KEY_COLUMNS: usize = 4;
const KEY_ROW_GAP: f32 = 8.0;
const KEY_COLUMN_GAP: f32 = 12.0;
const KEY_RADIUS: f32 = 8.0;
const KEY_PADDING: f32 = 16.0;
/// `.keyGroup { font-size: 1.25rem; font-weight: 600; line-height: 1.75rem }`, monospace.
const KEY_SIZE: f32 = 20.0;
const KEY_LINE: f32 = 28.0;
/// `.warning`, `.optionLabel { font-size: 0.875rem; line-height: 1.25rem }`.
const SMALL_SIZE: f32 = 14.0;
const SMALL_LINE: f32 = 20.0;
/// `.options { gap: 0.75rem; padding-top: 1rem }`.
const OPTIONS_PADDING: f32 = 16.0;

/// What the kit modal shows besides the key, which only [`view`] reads.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct KitModalModel {
    /// "I've stored my recovery kit somewhere safe" is ticked.
    pub saved: bool,
    /// "Done" answers (with the tick only).
    pub done: bool,
    /// The kit replaced an older one: [`REPLACED_DESCRIPTION`] instead of [`DESCRIPTION`].
    pub replaced: bool,
}

/// The kit modal while the store has a new kit to show.
#[must_use]
pub fn model(app: &App) -> Option<KitModalModel> {
    let kit = app.user_settings.account.kit_modal.as_ref()?;
    Some(KitModalModel {
        saved: kit.saved,
        done: kit.saved,
        replaced: kit.replaced,
    })
}

/// Whether the new kit shows over the screen rather than over Settings → Account: the
/// account is signed in and the settings are closed, as right after a sign-up on a username
/// instance, which offers the kit at once (#1352, `offerRecoveryKit`).
#[must_use]
pub fn open_over_screen(app: &App) -> bool {
    matches!(app.session.auth, flaxative_core::Auth::LoggedIn { .. })
        && app.ui.settings.is_none()
        && app.user_settings.account.kit_modal.is_some()
}

/// `base` with the new kit over it when [`open_over_screen`]: its controls send the
/// Account page's messages, through `to`.
pub fn over_screen<'a, M: Clone + 'a>(
    base: Element<'a, M>,
    app: &App,
    to: fn(AccountMessage) -> M,
) -> Element<'a, M> {
    match &app.user_settings.account.kit_modal {
        Some(kit) if open_over_screen(app) => {
            modal::over(base, view(kit).map(to), to(AccountMessage::CloseKit))
        }
        _ => base,
    }
}

/// "Your recovery kit": the description, the key in groups of four, the warning, "Copy",
/// the tick, "Done".
pub fn view<'a>(kit: &RecoveryKitModal) -> Element<'a, AccountMessage> {
    card(
        kit.key(),
        kit.saved,
        description(kit.replaced),
        KitMessages {
            copy: AccountMessage::CopyKey,
            set_saved: AccountMessage::SetKitSaved,
            done: AccountMessage::CloseKit,
        },
    )
}

/// What the kit card's controls send.
pub struct KitMessages<M> {
    /// "Copy".
    pub copy: M,
    /// The tick.
    pub set_saved: fn(bool) -> M,
    /// "Done" (with the tick only).
    pub done: M,
}

/// The kit card of [`view`] for `key`, with `description` under the title, sending
/// `messages`: also the login screen's after an account recovery (#1350).
pub fn card<'a, M: Clone + 'a>(
    key: &secrecy::SecretString,
    saved: bool,
    description: &'static str,
    messages: KitMessages<M>,
) -> Element<'a, M> {
    // The key is read here to draw it and is not kept: the groups are this frame's text.
    let groups: Vec<String> = key
        .expose_secret()
        .split(SEPARATOR)
        .map(str::to_owned)
        .collect();
    let mut grid = Column::new().spacing(KEY_ROW_GAP);
    for line in groups.chunks(KEY_COLUMNS) {
        let mut cells = Row::new().spacing(KEY_COLUMN_GAP);
        for group in line {
            cells = cells.push(
                text(group.clone())
                    .size(KEY_SIZE)
                    .line_height(LineHeight::Absolute(Pixels(KEY_LINE)))
                    .font(FONT_MONO_BOLD)
                    .width(Fill)
                    .align_x(Center)
                    .style(|theme: &Theme| text::Style {
                        color: Some(theme.colors().text_primary),
                    }),
            );
        }
        // A short last line keeps the columns of the others.
        for _ in line.len()..KEY_COLUMNS {
            cells = cells.push(iced::widget::space().width(Fill));
        }
        grid = grid.push(cells);
    }
    let grid = container(grid)
        .width(Fill)
        .padding(KEY_PADDING)
        .style(|theme: &Theme| {
            let colors = theme.colors();
            container::Style {
                background: Some(colors.background_secondary.into()),
                border: border::rounded(KEY_RADIUS)
                    .width(1.0)
                    .color(colors.background_modifier_accent),
                ..container::Style::default()
            }
        });
    let warning = text(t(WARNING))
        .size(SMALL_SIZE)
        .line_height(LineHeight::Absolute(Pixels(SMALL_LINE)))
        .style(palette::text::muted);
    let copy = button::secondary(t(COPY))
        .width(Length::Shrink)
        .height(SMALL_BUTTON_HEIGHT)
        .padding([0, 12])
        .on_press(messages.copy);
    // The copy is cleared after a while (#1469): said beside the button.
    let copy = row![
        copy,
        text(t(crate::files::SECRET_CLEARED_NOTE))
            .size(12.0)
            .line_height(LineHeight::Absolute(Pixels(16.0)))
            .width(Fill)
            .style(palette::text::muted),
    ]
    .spacing(12)
    .align_y(Center);
    let tick = row![
        checkbox(saved)
            .on_toggle(messages.set_saved)
            .size(16)
            .style(palette::checkbox::default),
        text(t(STORED))
            .size(SMALL_SIZE)
            .line_height(LineHeight::Absolute(Pixels(SMALL_LINE)))
            .width(Fill),
    ]
    .spacing(8)
    .align_y(Center);
    // `.options { border-top: 0.0625rem solid var(--background-modifier-accent) }`
    let options = column![
        super::border(),
        container(tick).padding(Padding {
            top: OPTIONS_PADDING,
            ..Padding::ZERO
        }),
    ];
    let content = column![
        modal::description(t(description).to_owned()),
        grid,
        warning,
        copy,
        options,
    ]
    .spacing(CONTENT_GAP);
    let done = button::primary(t(DONE)).on_press_maybe(saved.then_some(messages.done));
    modal::card(
        t(TITLE),
        None,
        content.into(),
        vec![done.into()],
        modal::SMALL,
    )
}

/// The description under the title: `reason === 'replaced'` chooses the replaced text
/// (`RecoveryKitModal.tsx:351-356`); the `recovered` one ([`RECOVERED_DESCRIPTION`]) is the
/// login screen's (#1350).
#[must_use]
pub fn description(replaced: bool) -> &'static str {
    if replaced {
        REPLACED_DESCRIPTION
    } else {
        DESCRIPTION
    }
}

/// "Create a new recovery kit?": the original's `ConfirmModal`, "Cancel" and "Create a new
/// kit".
pub fn confirm_view<'a>(creating: bool) -> Element<'a, AccountMessage> {
    let cancel = button::secondary(t(CANCEL));
    let confirm = button::primary(t(NEW_KIT_CONFIRM)).width(Length::Shrink);
    let footer: Vec<Element<'a, AccountMessage>> = if creating {
        vec![
            cancel.into(),
            super::account::spinning(confirm, palette::button::primary),
        ]
    } else {
        vec![
            cancel.on_press(AccountMessage::CancelNewKit).into(),
            confirm.on_press(AccountMessage::ConfirmNewKit).into(),
        ]
    };
    modal::card(
        t(NEW_KIT_TITLE),
        Some(AccountMessage::CancelNewKit),
        modal::description(t(NEW_KIT_DESCRIPTION).to_owned()),
        footer,
        modal::SMALL,
    )
}
