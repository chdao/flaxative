//! The danger zone's modals (Settings plan, Task 15; spec §8.6, rows 37, 38):
//! `fork:fluxer_app/src/features/auth/components/modals/{AccountDisableModal,
//! AccountDeleteModal}.{tsx,module.css}` and
//! `guild/components/modals/GuildOwnershipWarningModal.{tsx,module.css}`.
//!
//! The store opens them (`app.user_settings.account.danger`) and sends nothing before the
//! modal's own "Disable account" or "Delete account"; the identity check comes after it.
//! While the user owns a community "Delete account" opens the warning instead, which names
//! the communities (the first three, then "and N more", as the original) and has no button
//! that sends anything. A refusal shows above the footer (the original pushes an error
//! modal over it). "within 14 days" is the server's default grace period, hard-coded by the
//! original too.

use flaxative_core::settings::account::{DangerModal, OwnedGuild};
use iced::widget::text::LineHeight;
use iced::widget::{Column, column, container, row, text};
use iced::{Center, Fill, Length, Pixels, border};

use super::account::{AccountMessage, DELETE_ACCOUNT, DISABLE_ACCOUNT};
use crate::Element;
use crate::theme::fonts::{FONT_SANS_MEDIUM, FONT_SANS_SEMIBOLD};
use crate::theme::{Theme, palette};
use crate::widgets::message_content::invite::guild_icon;
use crate::widgets::{button, modal, text_input};

/// `AccountDisableModal.tsx:37-38`.
pub const DISABLE_TEXT: &str = "Disabling your account will sign you out of all sessions. You \
                                can re-enable your account at any time by signing in again.";
/// `AccountDeleteModal.tsx:41-42`.
pub const DELETE_QUESTION: &str = "Are you sure you want to delete your account? This action \
                                   will schedule your account for permanent deletion.";
/// `AccountDeleteModal.tsx:48`.
pub const IMPORTANT_INFORMATION: &str = "Important information";
/// The timeline (`AccountDeleteModal.tsx:53-62`).
pub const DELETE_POINTS: [&str; 4] = [
    "You can cancel the deletion process within 14 days",
    "After 14 days, your account will be permanently deleted",
    "Once deletion is processed, you cannot recover access to your account",
    "After your account is deleted, you will not be able to delete the messages you sent",
];
/// `AccountDeleteModal.tsx:71-72`, with `formatUserSettingsPath(i18n, 'privacy_safety')`:
/// `USER_SETTINGS_LABEL_DESCRIPTOR` ("User settings", `SettingsConstants.tsx:338`) and
/// `PRIVACY_DESCRIPTOR` ("Privacy", `section_registry/SharedDescriptors.ts:729`) joined by
/// " > ".
pub const DELETE_DISCLAIMER: &str = "If you want to export your data or delete your messages \
                                     first, please visit User settings > Privacy before \
                                     proceeding.";
/// Every text of the delete modal but its title and buttons, in order.
pub const DELETE_TEXTS: [&str; 7] = [
    DELETE_QUESTION,
    IMPORTANT_INFORMATION,
    DELETE_POINTS[0],
    DELETE_POINTS[1],
    DELETE_POINTS[2],
    DELETE_POINTS[3],
    DELETE_DISCLAIMER,
];
/// `CANNOT_DELETE_ACCOUNT_DESCRIPTOR` (`GuildOwnershipWarningModal.tsx:13`).
pub const CANNOT_DELETE_ACCOUNT: &str = "Cannot delete account";
/// `GuildOwnershipWarningModal.tsx:37-38`.
pub const OWNS_COMMUNITIES: &str = "You cannot delete your account while you own communities. \
                                    Transfer ownership of the following communities first:";
/// `GuildOwnershipWarningModal.tsx:65`.
pub const AND_MORE: &str = "and {count} more";
/// `GuildOwnershipWarningModal.tsx:70`, with `formatGuildSettingsPath(i18n, 'overview')`:
/// "Community settings" (`GuildSettingsConstants.ts:237`) and "Overview" (`:45`).
pub const TRANSFER_HELP: &str = "To transfer ownership, go to Community settings > Overview and \
                                 use the transfer ownership option.";
/// The footers' "Cancel".
pub const CANCEL: &str = "Cancel";
/// The warning lists this many communities by name (`ownedGuilds.slice(0, 3)`).
pub const LISTED: usize = 3;

/// `.content { gap: 1rem }`; `.infoSection`, `.guildList { gap: 0.5rem }`.
const CONTENT_GAP: f32 = 16.0;
const LIST_GAP: f32 = 8.0;
/// `TimelineList`: `.item { padding-inline-start: 1rem; font-size: 0.875rem; line-height:
/// 1.25rem }`, its dot 0.375rem.
const ITEM_INDENT: f32 = 16.0;
const ITEM_SIZE: f32 = 14.0;
const ITEM_LINE: f32 = 20.0;
const DOT: f32 = 6.0;
/// `.guildItem { gap: 0.75rem; border-radius: 0.375rem; padding: 0.75rem }`, the icon
/// 2.5rem.
const GUILD_GAP: f32 = 12.0;
const GUILD_RADIUS: f32 = 6.0;
const GUILD_PADDING: f32 = 12.0;
const GUILD_ICON: f32 = 40.0;

/// The open danger modal.
pub fn view<'a>(danger: &DangerModal) -> Element<'a, AccountMessage> {
    match danger {
        DangerModal::Disable { submitting, error } => disable(*submitting, error.clone()),
        DangerModal::Delete { submitting, error } => delete(*submitting, error.clone()),
        DangerModal::OwnsCommunities(guilds) => owner_warning(guilds),
    }
}

/// "Disable account": the text, "Cancel" and the primary "Disable account".
fn disable<'a>(submitting: bool, error: Option<String>) -> Element<'a, AccountMessage> {
    let content = Column::new()
        .spacing(CONTENT_GAP)
        .push(modal::description(DISABLE_TEXT.to_owned()))
        .push(error.map(text_input::error_text));
    let confirm = button::primary(DISABLE_ACCOUNT).width(Length::Shrink);
    modal::card(
        DISABLE_ACCOUNT,
        Some(AccountMessage::CloseDanger),
        content.into(),
        footer(confirm, true, submitting, AccountMessage::ConfirmDisable),
        modal::SMALL,
    )
}

/// "Delete account": the question, "Important information" and its timeline, the
/// disclaimer, "Cancel" and the red "Delete account".
fn delete<'a>(submitting: bool, error: Option<String>) -> Element<'a, AccountMessage> {
    let timeline = Column::with_children(DELETE_POINTS.iter().map(|point| timeline_item(point)))
        .spacing(LIST_GAP);
    let info = column![
        text(IMPORTANT_INFORMATION)
            .size(ITEM_SIZE)
            .line_height(LineHeight::Absolute(Pixels(ITEM_LINE)))
            .font(FONT_SANS_SEMIBOLD)
            .style(primary),
        timeline,
    ]
    .spacing(LIST_GAP);
    let content = Column::new()
        .spacing(CONTENT_GAP)
        .push(modal::description(DELETE_QUESTION.to_owned()))
        .push(info)
        .push(modal::description(DELETE_DISCLAIMER.to_owned()))
        .push(error.map(text_input::error_text));
    let confirm = button::secondary(DELETE_ACCOUNT)
        .style(palette::button::danger)
        .width(Length::Shrink);
    modal::card(
        DELETE_ACCOUNT,
        Some(AccountMessage::CloseDanger),
        content.into(),
        footer(confirm, false, submitting, AccountMessage::ConfirmDelete),
        modal::SMALL,
    )
}

/// "Cancel" and `confirm`, which spins while the request is on its way.
fn footer<'a>(
    confirm: iced::widget::Button<'a, AccountMessage, Theme>,
    primary: bool,
    submitting: bool,
    press: AccountMessage,
) -> Vec<Element<'a, AccountMessage>> {
    let cancel = button::secondary(CANCEL);
    if submitting {
        vec![
            cancel.into(),
            super::account::spinning(
                confirm,
                if primary {
                    palette::button::primary
                } else {
                    palette::button::danger
                },
            ),
        ]
    } else {
        vec![
            cancel.on_press(AccountMessage::CloseDanger).into(),
            confirm.on_press(press).into(),
        ]
    }
}

/// A `TimelineList` item: the dot in `--brand-primary-light`, the text.
fn timeline_item<'a>(point: &str) -> Element<'a, AccountMessage> {
    let dot = container(iced::widget::space())
        .width(DOT)
        .height(DOT)
        .style(|theme: &Theme| container::Style {
            background: Some(crate::theme::palette::timeline_dot(theme).into()),
            border: border::rounded(DOT / 2.0),
            ..container::Style::default()
        });
    // `.item::before { top: 0.5rem; inset-inline-start: 0.125rem }`.
    let dot = container(dot)
        .padding(iced::Padding {
            top: 7.0,
            left: 2.0,
            ..iced::Padding::ZERO
        })
        .width(ITEM_INDENT);
    row![
        dot,
        text(point.to_owned())
            .size(ITEM_SIZE)
            .line_height(LineHeight::Absolute(Pixels(ITEM_LINE)))
            .style(primary)
            .width(Fill),
    ]
    .into()
}

/// "Cannot delete account": the communities by name, no footer; the X closes it.
fn owner_warning<'a>(guilds: &[OwnedGuild]) -> Element<'a, AccountMessage> {
    let mut list = Column::new().spacing(LIST_GAP);
    for guild in guilds.iter().take(LISTED) {
        list = list.push(
            container(
                row![
                    guild_icon(&guild.name, GUILD_ICON),
                    text(guild.name.clone())
                        .size(ITEM_SIZE)
                        .font(FONT_SANS_MEDIUM)
                        .style(primary)
                        .width(Fill),
                ]
                .spacing(GUILD_GAP)
                .align_y(Center),
            )
            .width(Fill)
            .padding(GUILD_PADDING)
            .style(|theme: &Theme| {
                let colors = theme.colors();
                container::Style {
                    background: Some(colors.background_secondary.into()),
                    border: border::rounded(GUILD_RADIUS)
                        .width(1.0)
                        .color(colors.background_header_secondary),
                    ..container::Style::default()
                }
            }),
        );
    }
    let remaining = guilds.len().saturating_sub(LISTED);
    if remaining > 0 {
        list = list.push(
            container(modal::description(
                AND_MORE.replace("{count}", &remaining.to_string()),
            ))
            .center_x(Fill),
        );
    }
    let content = column![
        modal::description(OWNS_COMMUNITIES.to_owned()),
        list,
        modal::description(TRANSFER_HELP.to_owned()),
    ]
    .spacing(CONTENT_GAP);
    modal::card(
        CANNOT_DELETE_ACCOUNT,
        Some(AccountMessage::CloseDanger),
        content.into(),
        Vec::new(),
        modal::SMALL,
    )
}

fn primary(theme: &Theme) -> text::Style {
    text::Style {
        color: Some(theme.colors().text_primary),
    }
}
