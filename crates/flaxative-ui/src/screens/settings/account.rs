//! Account → "Sign-in details" and "Danger zone" (Settings plan, Task 15; spec §8.2, §8.3,
//! §8.6, rows 25–27, 37, 38):
//! `fork:fluxer_app/src/features/user/components/modals/tabs/account_security_tab/{AccountTab,
//! RecoveryKitSettings,DangerZoneTab,AccountSecurityCard}.{tsx,module.css}`.
//!
//! The page draws the store's `account_page` and emits `AccountAction`s; the rules (what is
//! valid, what is sent, when, behind which identity check) are the core's
//! (`flaxative_core::settings::account`). On a username instance (`session.username_sign_in`,
//! the owner's) the card has no email row, "Change password" opens the one-request modal
//! ([`password_modal`](super::password_modal)) and the recovery kit row with its reminder is
//! shown; on an email instance the masked address with "Reveal", and the password row's
//! sentence instead of a button. "Log out" stays under the card. The Security section
//! between the two is Task 16's: `screens/settings/mod.rs` lists the tab's sections, and the
//! "security" one gets its own panel there; this page does not draw it.
//!
//! What the screen keeps itself is [`State`]: "Reveal", and the two password fields while
//! the modal is open. The fields hold secrets: they are [`Typed`], dropped when the store's
//! modal closes ([`forget_closed`]), and [`State`]'s `Debug` is its name only. The recovery key is
//! read from the store's modal only to draw it and, on "Copy", to put it on the clipboard.
//! [`over`] puts the page's open modal over the screen.

use std::fmt;

use flaxative_core::selectors::settings_pages::{
    AccountPage, CREATE_RECOVERY_KIT, account_page, time_settings,
};
use flaxative_core::settings::account::{AccountAction, mask_email};
use flaxative_core::settings::{SettingsAction, Typed};
use flaxative_core::time::format;
use flaxative_core::{App, UserAction};
use flaxative_i18n::{msg, t, tf};
use iced::widget::text;
use iced::widget::text::LineHeight;
use iced::widget::{Button, Column, Row, button as iced_button, column, container, row, stack};
use iced::{Center, Color, Fill, Length, Padding, Pixels, border};
use secrecy::ExposeSecret;

use super::{Message, Outcome, danger_modals, password_modal, recovery_kit_modal, section};
use crate::Element;
use crate::theme::fonts::FONT_SANS_MEDIUM;
use crate::theme::{DARK, Theme, palette};
use crate::widgets::{button, modal};

/// The section's title (`AccountSecuritySections.tsx:28`).
pub const SIGN_IN_DETAILS: &str = msg!("Sign-in details");
/// `DANGER_ZONE_DESCRIPTOR` (`AccountSecuritySections.tsx:36`).
pub const DANGER_ZONE: &str = msg!("Danger zone");
/// The email row (`AccountTab.tsx:82`).
pub const EMAIL_ADDRESS: &str = msg!("Email address");
/// `REVEAL_DESCRIPTOR` (`user/utils/UserMessageDescriptors.ts:358`).
pub const REVEAL: &str = msg!("Reveal");
/// `HIDE_EMAIL_TOGGLE_DESCRIPTOR` (`UserMessageDescriptors.ts:353`).
pub const HIDE: &str = msg!("Hide");
/// An email instance's account without an address (`AccountTab.tsx:131`).
pub const NO_EMAIL_ADDRESS_SET: &str = msg!("No email address set");
/// The password row (`AccountTab.tsx:215`).
pub const PASSWORD: &str = msg!("Password");
/// `AccountTab.tsx:218`: `{0}` is the relative date.
pub const LAST_CHANGED: &str = msg!("Last changed: {0}");
/// `AccountTab.tsx:220`.
pub const LAST_CHANGED_NEVER: &str = msg!("Last changed: never");
/// The row's button (`AccountTab.tsx:237`).
pub const CHANGE_PASSWORD: &str = msg!("Change password");
/// The recovery kit row (`RecoveryKitSettings.tsx:93`).
pub const RECOVERY_KIT: &str = msg!("Recovery kit");
/// `RecoveryKitSettings.tsx:86`: `{0}` is the relative date.
pub const CREATED: &str = msg!("Created: {0}");
/// `RecoveryKitSettings.tsx:88`: the kit's status is not known yet, or has no date.
pub const KIT_PURPOSE: &str = msg!("Lets you reset your password if you forget it.");
/// `RecoveryKitSettings.tsx:95`.
pub const NO_KIT_YET: &str = msg!("You don't have a recovery kit yet");
/// The reminder's title (`RecoveryKitSettings.tsx:119`).
pub const SAVE_A_RECOVERY_KIT: &str = msg!("Save a recovery kit");
/// The reminder's text (`RecoveryKitSettings.tsx:142`).
pub const KIT_REMINDER: &str =
    msg!("If you forget your password, a recovery kit is the only way back into your account.");
/// The reminder's second button (`RecoveryKitSettings.tsx:136`).
pub const NOT_NOW: &str = msg!("Not now");
/// The native client's own button under the card (Foundation).
pub const LOG_OUT: &str = msg!("Log out");
/// `DISABLE_ACCOUNT_DESCRIPTOR` (`i18n/utils/CommonMessageDescriptors.ts:452`).
pub const DISABLE_ACCOUNT: &str = msg!("Disable account");
/// `DangerZoneTab.tsx:67`.
pub const DISABLE_DESCRIPTION: &str =
    msg!("Temporarily disable your account. You can reactivate it later by signing back in.");
/// `DELETE_ACCOUNT_DESCRIPTOR` (`CommonMessageDescriptors.ts:456`).
pub const DELETE_ACCOUNT: &str = msg!("Delete account");
/// `DangerZoneTab.tsx:83`.
pub const DELETE_DESCRIPTION: &str =
    msg!("Permanently delete your account and all associated data. This action cannot be undone.");

/// `.card { border-radius: 0.75rem }`.
const CARD_RADIUS: f32 = 12.0;
/// `.row { padding: var(--spacing-3) var(--spacing-4); gap: var(--spacing-4) }`.
const ROW_PADDING: Padding = Padding {
    top: 12.0,
    right: 16.0,
    bottom: 12.0,
    left: 16.0,
};
const ROW_GAP: f32 = 16.0;
/// `.rowText { gap: 0.125rem }`.
const ROW_TEXT_GAP: f32 = 2.0;
/// `.rowLabel { font-size: 0.875rem; font-weight: 500 }`.
const LABEL_SIZE: f32 = 14.0;
const LABEL_LINE: f32 = 20.0;
/// `.rowDescription`, `.rowWarning`, `.toggleButton`: `font-size: 0.8125rem; line-height:
/// 1.4`.
const SMALL_SIZE: f32 = 13.0;
const SMALL_LINE: f32 = 18.2;
/// `.emailRow { gap: 0.5rem }`, `.rowActions { gap: var(--spacing-2) }`.
const INLINE_GAP: f32 = 8.0;
/// `Button small`: 32 px high, 12 px each side.
pub(crate) const SMALL_BUTTON_HEIGHT: f32 = 32.0;

/// What "Sign-in details" shows: the store's page and its dates as written.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct AccountModel {
    pub page: AccountPage,
    /// "Last changed: …" or "Last changed: never".
    pub password_changed: String,
    /// The kit row's description ("Created: …", or what a kit is for); `None` while the
    /// account has none (the warning then).
    pub kit_description: Option<String>,
}

/// The page while someone is logged in.
#[must_use]
pub fn model(app: &App) -> Option<AccountModel> {
    let page = account_page(app)?;
    let password_changed = match page.password_last_changed_at {
        Some(at) => tf!(LAST_CHANGED, 0 = relative(app, at)),
        None => t(LAST_CHANGED_NEVER).to_owned(),
    };
    let kit_description = page.kit.as_ref().filter(|kit| !kit.missing).map(|kit| {
        kit.created_at.map_or_else(
            || t(KIT_PURPOSE).to_owned(),
            |at| tf!(CREATED, 0 = relative(app, at)),
        )
    });
    Some(AccountModel {
        page,
        password_changed,
        kit_description,
    })
}

/// "Danger zone" is shown while someone is logged in.
#[must_use]
pub fn danger_zone(app: &App) -> bool {
    app.session.user().is_some()
}

/// `getRelativeDateString`, on the store's clock, in the system's time zone and the
/// account's formats.
fn relative(app: &App, at: fluxer_proto::Timestamp) -> String {
    format::relative_date(
        at.as_offset_date_time(),
        app.notif_settings.now().as_offset_date_time(),
        app.utc_offset(),
        time_settings(app),
    )
}

/// Which password field.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum PasswordField {
    /// "New password".
    New,
    /// "Confirm new password".
    Confirm,
}

/// What the user did on the page or in its modals. A typed password is [`Typed`], whose
/// `Debug` is its name.
#[derive(Clone, Debug, PartialEq)]
pub enum AccountMessage {
    /// "Reveal" / "Hide" next to the masked address.
    ToggleEmail,
    /// "Change password".
    OpenPassword,
    /// A password field's new text.
    PasswordInput(PasswordField, Typed),
    /// "Change password" in the modal, or Enter in a field.
    SubmitPassword,
    /// "Cancel", the X, Escape, the backdrop.
    ClosePassword,
    /// The kit row's button.
    CreateKit,
    /// The reminder's "Create recovery kit".
    CreateKitFromReminder,
    /// The reminder's "Not now".
    DismissKitReminder,
    /// "Create a new kit" in the confirm.
    ConfirmNewKit,
    /// "Cancel" in the confirm, Escape, the backdrop.
    CancelNewKit,
    /// "I've stored my recovery kit somewhere safe".
    SetKitSaved(bool),
    /// "Copy" in the kit modal.
    CopyKey,
    /// "Done", Escape, the backdrop: closes only with the tick (the store's rule).
    CloseKit,
    /// "Disable account".
    OpenDisable,
    /// "Disable account" in the modal.
    ConfirmDisable,
    /// "Delete account".
    OpenDelete,
    /// "Delete account" in the modal.
    ConfirmDelete,
    /// "Cancel", the X, Escape, the backdrop of a danger modal.
    CloseDanger,
}

/// What the page keeps itself: "Reveal", and the password fields while the modal is open.
/// Its `Debug` is its name: the fields are secrets.
#[derive(Clone, Default, PartialEq)]
pub struct State {
    /// The address is shown in full.
    pub email_revealed: bool,
    new_password: Option<Typed>,
    confirm: Option<Typed>,
    /// The password modal was open at the last [`focus`].
    shown: bool,
}

impl fmt::Debug for State {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str("State")
    }
}

impl State {
    /// The text of a field, for its input widget and the store's check only.
    #[must_use]
    pub fn field(&self, field: PasswordField) -> &str {
        let value = match field {
            PasswordField::New => &self.new_password,
            PasswordField::Confirm => &self.confirm,
        };
        value.as_ref().map_or("", |typed| typed.0.expose_secret())
    }

    /// Something is kept of either field.
    #[must_use]
    pub fn holds_a_password(&self) -> bool {
        self.new_password.is_some() || self.confirm.is_some()
    }

    fn forget_password(&mut self) {
        self.new_password = None;
        self.confirm = None;
    }
}

/// Takes in a new snapshot: the fields are forgotten once the store's password modal is
/// closed (changed, cancelled, logged out). `settings::sync` calls it.
pub fn forget_closed(state: &mut State, app: &App) {
    if app.user_settings.account.password.is_none() {
        state.forget_password();
    }
}

/// Names the first password field when the store's modal has just opened: it takes the
/// keyboard focus (the original's `autoFocus`). The shell calls it on every snapshot.
pub fn focus(state: &mut State, app: &App) -> Option<&'static str> {
    let open = app.user_settings.account.password.is_some();
    let before = std::mem::replace(&mut state.shown, open);
    (open && !before).then_some(password_modal::NEW_PASSWORD_ID)
}

/// Turns a message into what the shell has to do: the store's action, the key for the
/// clipboard, or nothing.
pub fn update(state: &mut State, message: AccountMessage, app: &App) -> Outcome {
    let account = &app.user_settings.account;
    let editable = account
        .password
        .as_ref()
        .is_some_and(|modal| !modal.submitting);
    let action = match message {
        AccountMessage::ToggleEmail => {
            state.email_revealed = !state.email_revealed;
            return Outcome::None;
        }
        AccountMessage::PasswordInput(field, text) => {
            if editable {
                match field {
                    PasswordField::New => state.new_password = Some(text),
                    PasswordField::Confirm => state.confirm = Some(text),
                }
            }
            return Outcome::None;
        }
        AccountMessage::SubmitPassword => {
            if !editable {
                return Outcome::None;
            }
            // The text leaves the view here, for the store's check and its one request.
            AccountAction::SubmitPassword {
                new_password: Typed::new(state.field(PasswordField::New)),
                confirm: Typed::new(state.field(PasswordField::Confirm)),
            }
        }
        AccountMessage::ClosePassword => {
            state.forget_password();
            AccountAction::ClosePassword
        }
        AccountMessage::CopyKey => {
            // Only on the press, and only the open modal's key.
            return account
                .kit_modal
                .as_ref()
                .map_or(Outcome::None, |kit| Outcome::CopySecret(kit.key().clone()));
        }
        AccountMessage::OpenPassword => AccountAction::OpenPassword,
        AccountMessage::CreateKit => AccountAction::CreateKit,
        AccountMessage::CreateKitFromReminder => AccountAction::CreateKitFromReminder,
        AccountMessage::DismissKitReminder => AccountAction::DismissKitReminder,
        AccountMessage::ConfirmNewKit => AccountAction::ConfirmNewKit,
        AccountMessage::CancelNewKit => AccountAction::CancelNewKit,
        AccountMessage::SetKitSaved(saved) => AccountAction::SetKitSaved(saved),
        AccountMessage::CloseKit => AccountAction::CloseKit,
        AccountMessage::OpenDisable => AccountAction::OpenDisable,
        AccountMessage::ConfirmDisable => AccountAction::ConfirmDisable,
        AccountMessage::OpenDelete => AccountAction::OpenDelete,
        AccountMessage::ConfirmDelete => AccountAction::ConfirmDelete,
        AccountMessage::CloseDanger => AccountAction::CloseDanger,
    };
    Outcome::Action(UserAction::Settings(SettingsAction::Account(action)))
}

fn account(message: AccountMessage) -> Message {
    Message::Account(message)
}

/// `base` with the page's open modal over it: the password modal, the confirm before a new
/// kit, the new kit, or a danger modal.
pub fn over<'a>(base: Element<'a, Message>, app: &App, state: &State) -> Element<'a, Message> {
    let store = &app.user_settings.account;
    if let Some(shown) = password_modal::model(app, state) {
        let close = account(AccountMessage::ClosePassword);
        // Escape closes before the focused field can take it to unfocus itself.
        return crate::screens::main::screenshare::picker::on_escape_first(
            modal::over(
                base,
                password_modal::view(&shown, state).map(account),
                close.clone(),
            ),
            close,
        );
    }
    if let Some(kit) = &store.kit_modal {
        return modal::over(
            base,
            recovery_kit_modal::view(kit).map(account),
            account(AccountMessage::CloseKit),
        );
    }
    if store.kit_confirm {
        return modal::over(
            base,
            recovery_kit_modal::confirm_view(store.kit_creating).map(account),
            account(AccountMessage::CancelNewKit),
        );
    }
    if let Some(danger) = &store.danger {
        return modal::over(
            base,
            danger_modals::view(danger).map(account),
            account(AccountMessage::CloseDanger),
        );
    }
    base
}

/// Draws "Sign-in details": the reminder, the card of sign-in rows, "Log out".
pub fn view<'a>(model: &AccountModel, state: &State) -> Element<'a, Message> {
    let page = &model.page;
    let mut rows: Vec<Element<'a, Message>> = Vec::new();
    if !page.username_sign_in {
        rows.push(email_row(page.email.as_deref(), state.email_revealed));
    }
    let mut password = RowText::new(t(PASSWORD)).description(&model.password_changed);
    if let Some(sentence) = page.password_sentence {
        password = password.description(t(sentence));
    }
    let password_action = page.can_change_password.then(|| {
        small_button(
            t(CHANGE_PASSWORD),
            false,
            Some(account(AccountMessage::OpenPassword)),
        )
        .into()
    });
    rows.push(card_row(password, password_action));
    let creating = page.kit.as_ref().is_some_and(|kit| kit.creating);
    if let Some(kit) = &page.kit {
        let mut text = RowText::new(t(RECOVERY_KIT));
        if let Some(description) = &model.kit_description {
            text = text.description(description);
        }
        if kit.missing {
            text = text.warning(t(NO_KIT_YET));
        }
        let action = if creating {
            submitting_button(t(kit.button), kit.missing)
        } else {
            small_button(
                t(kit.button),
                kit.missing,
                Some(account(AccountMessage::CreateKit)),
            )
            .into()
        };
        rows.push(card_row(text, Some(action)));
    }
    let mut content = Column::new().spacing(DARK.spacing.s4).width(Fill);
    if page.kit_reminder {
        let create = if creating {
            submitting_button(t(CREATE_RECOVERY_KIT), true)
        } else {
            small_button(
                t(CREATE_RECOVERY_KIT),
                true,
                Some(account(AccountMessage::CreateKitFromReminder)),
            )
            .into()
        };
        let not_now = small_button(
            t(NOT_NOW),
            false,
            Some(account(AccountMessage::DismissKitReminder)),
        );
        let actions = row![create, not_now].spacing(INLINE_GAP);
        content = content.push(super::system_shortcuts::warning_alert(
            Some(t(SAVE_A_RECOVERY_KIT)),
            t(KIT_REMINDER),
            Some(actions.into()),
        ));
    }
    content = content.push(card(rows)).push(
        button::secondary(t(LOG_OUT))
            .style(palette::button::danger)
            .width(96)
            .on_press(Message::LogOut),
    );
    section(t(SIGN_IN_DETAILS), None, Some(content.into()))
}

/// Draws "Danger zone": "Disable account" and "Delete account".
pub fn danger_zone_view<'a>() -> Element<'a, Message> {
    let disable = card_row(
        RowText::new(t(DISABLE_ACCOUNT)).description(t(DISABLE_DESCRIPTION)),
        Some(
            small_button(
                t(DISABLE_ACCOUNT),
                false,
                Some(account(AccountMessage::OpenDisable)),
            )
            .into(),
        ),
    );
    let delete = card_row(
        RowText::new(t(DELETE_ACCOUNT)).description(t(DELETE_DESCRIPTION)),
        Some(
            small_button(
                t(DELETE_ACCOUNT),
                false,
                Some(account(AccountMessage::OpenDelete)),
            )
            .style(palette::button::danger)
            .into(),
        ),
    );
    section(t(DANGER_ZONE), None, Some(card(vec![disable, delete])))
}

/// The email row: the masked address (or the whole one) with "Reveal" / "Hide"; the warning
/// without an address.
fn email_row<'a>(email: Option<&str>, revealed: bool) -> Element<'a, Message> {
    let Some(email) = email else {
        return card_row(
            RowText::new(t(EMAIL_ADDRESS)).warning(t(NO_EMAIL_ADDRESS_SET)),
            None,
        );
    };
    let shown = if revealed {
        email.to_owned()
    } else {
        mask_email(email)
    };
    // `.toggleButton { color: var(--text-link); font-size: 0.8125rem }`
    let toggle = iced_button(
        text(t(if revealed { HIDE } else { REVEAL }))
            .size(SMALL_SIZE)
            .line_height(LineHeight::Absolute(Pixels(SMALL_LINE)))
            .style(palette::text::link),
    )
    .padding(0)
    .style(|_: &Theme, _| iced_button::Style::default())
    .on_press(account(AccountMessage::ToggleEmail));
    let value = row![small_text(shown, muted), toggle]
        .spacing(INLINE_GAP)
        .align_y(Center);
    container(
        column![label(t(EMAIL_ADDRESS)), value]
            .spacing(ROW_TEXT_GAP)
            .width(Fill),
    )
    .padding(ROW_PADDING)
    .width(Fill)
    .into()
}

/// The text side of an `AccountSecurityRow`: the label, its descriptions, its warning.
pub(crate) struct RowText {
    label: String,
    descriptions: Vec<String>,
    warning: Option<String>,
}

impl RowText {
    pub(crate) fn new(label: &str) -> Self {
        Self {
            label: label.to_owned(),
            descriptions: Vec::new(),
            warning: None,
        }
    }

    #[must_use]
    pub(crate) fn description(mut self, text: &str) -> Self {
        self.descriptions.push(text.to_owned());
        self
    }

    #[must_use]
    pub(crate) fn warning(mut self, text: &str) -> Self {
        self.warning = Some(text.to_owned());
        self
    }
}

/// `AccountSecurityRow`: the text on the left (`--text-primary` label, `--text-primary-muted`
/// descriptions, the warning in `--alert-warning-color`), the actions on the right.
pub(crate) fn card_row<'a, M: 'a>(
    content: RowText,
    actions: Option<Element<'a, M>>,
) -> Element<'a, M> {
    let mut lines = Column::new()
        .spacing(ROW_TEXT_GAP)
        .width(Fill)
        .push(label(&content.label));
    for description in content.descriptions {
        lines = lines.push(small_text(description, muted));
    }
    if let Some(warning) = content.warning {
        lines = lines.push(small_text(warning, |theme: &Theme| text::Style {
            color: Some(theme.colors().alert_warning_color),
        }));
    }
    container(
        Row::new()
            .push(lines)
            .push(actions)
            .spacing(ROW_GAP)
            .align_y(Center),
    )
    .padding(ROW_PADDING)
    .width(Fill)
    .into()
}

/// `AccountSecurityCard` without a header: the rows, a line between them, in a rounded
/// `--background-modifier-accent` border.
pub(crate) fn card<'a, M: 'a>(rows: Vec<Element<'a, M>>) -> Element<'a, M> {
    let mut column = Column::new().width(Fill);
    for (index, row) in rows.into_iter().enumerate() {
        if index > 0 {
            // `.row { border-top: 0.0625rem solid var(--background-modifier-accent) }`
            column = column.push(super::border());
        }
        column = column.push(row);
    }
    container(column)
        .width(Fill)
        .style(|theme: &Theme| container::Style {
            border: border::rounded(CARD_RADIUS)
                .width(1.0)
                .color(theme.colors().background_modifier_accent),
            text_color: Some(theme.colors().text_primary),
            ..container::Style::default()
        })
        .into()
}

fn label<'a, M: 'a>(content: &str) -> Element<'a, M> {
    text(content.to_owned())
        .size(LABEL_SIZE)
        .line_height(LineHeight::Absolute(Pixels(LABEL_LINE)))
        .font(FONT_SANS_MEDIUM)
        .style(|theme: &Theme| text::Style {
            color: Some(theme.colors().text_primary),
        })
        .into()
}

fn muted(theme: &Theme) -> text::Style {
    text::Style {
        color: Some(theme.colors().text_primary_muted),
    }
}

fn small_text<'a, M: 'a>(
    content: String,
    style: impl Fn(&Theme) -> text::Style + 'a,
) -> Element<'a, M> {
    text(content)
        .size(SMALL_SIZE)
        .line_height(LineHeight::Absolute(Pixels(SMALL_LINE)))
        .style(style)
        .into()
}

/// `Button small`: the primary or secondary one, as wide as its label; disabled without
/// `press`.
pub(crate) fn small_button<'a, M: 'a>(
    label: &str,
    primary: bool,
    press: Option<M>,
) -> Button<'a, M, Theme> {
    let widget = if primary {
        button::primary(label)
    } else {
        button::secondary(label)
    };
    widget
        .width(Length::Shrink)
        .height(SMALL_BUTTON_HEIGHT)
        .padding([0, 12])
        .on_press_maybe(press)
}

/// A small button whose request is on its way.
fn submitting_button<'a, M: Clone + 'a>(label: &str, primary: bool) -> Element<'a, M> {
    spinning(
        small_button(label, primary, None),
        if primary {
            palette::button::primary
        } else {
            palette::button::secondary
        },
    )
}

/// `widget` as the original's `Button submitting`: drawn in `style` as when active, its label
/// kept for the width but hidden, the spinner over it; it does not answer.
pub(crate) fn spinning<'a, M: Clone + 'a>(
    widget: Button<'a, M, Theme>,
    style: fn(&Theme, iced_button::Status) -> iced_button::Style,
) -> Element<'a, M> {
    let hidden = widget.style(move |theme: &Theme, _| iced_button::Style {
        text_color: Color::TRANSPARENT,
        ..style(theme, iced_button::Status::Active)
    });
    stack![
        hidden,
        container(crate::screens::entity_settings::bar::spinner()).center(Fill),
    ]
    .into()
}
