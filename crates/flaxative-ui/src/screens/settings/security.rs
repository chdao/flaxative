//! Account → "Security" (Settings plan Task 16; spec §8.5, rows 30–32, the "Manage" rows of
//! §15 D1): `fork:fluxer_app/src/features/user/components/modals/tabs/account_security_tab/
//! SecurityTab.tsx` and its `AccountSecurityCard.{tsx,module.css}`, as three cards:
//!
//! - "Two-factor authentication": "Authenticator app" with "Set up" ([`totp_modal`]) or
//!   "Turn off", and, while it is on, "Backup codes" with "View codes"
//!   ([`backup_codes_modal`]).
//! - "Passkeys": the list with "Rename" and "Delete" (both behind the identity check, which
//!   the shell draws), and the sentence that adding one is done in the web app. There is no
//!   "Add passkey" button (row 33) and no "Require a passkey as your second factor" switch
//!   (row 34, spec §15 D2).
//! - "Apps and devices": "Authorized apps" and "Devices", each with "Manage", which open
//!   their pages ([`authorized_apps`], [`devices`]); the pages stay in the navigation too.
//!
//! The section only draws `flaxative_core::selectors::settings_pages::security_page` and the
//! modals' state of `app.user_settings.security`, and sends `SecurityAction`s. What it keeps
//! itself ([`State`]) is what the fields hold while their modal is open (the code, a
//! passkey's new name) and which device or application has its details open; [`sync`]
//! drops each as soon as its modal is gone. `State` and [`Message`] debug without any of it.
//!
//! The Account page shows this section with its other sections: the settings screen's
//! `Panel::Security` is the tab's "security" section, so `account.rs` needs no line for it.
//! A page that draws the section itself calls [`view`] with [`model`]'s answer.
//!
//! [`totp_modal`]: super::totp_modal
//! [`backup_codes_modal`]: super::backup_codes_modal
//! [`authorized_apps`]: super::authorized_apps
//! [`devices`]: super::devices

use std::fmt;

use flaxative_core::settings::Private;
use flaxative_core::settings::security::SecurityAction;
use flaxative_core::{App, SettingsTab, UserAction};
use flaxative_i18n::{msg, t, tf};
use fluxer_proto::Snowflake;
use iced::widget::text::LineHeight;
use iced::widget::{Column, Row, button, column, container, row, space, stack, text};
use iced::{Center, Color, Fill, Length, Padding, Pixels, border};
use secrecy::{ExposeSecret, SecretString};

use super::{Outcome, authorized_apps, backup_codes_modal, devices, section, totp_modal};
use crate::Element;
use crate::theme::fonts::{FONT_SANS_MEDIUM, FONT_SANS_SEMIBOLD};
use crate::theme::{DARK, Theme, palette};
use crate::widgets::{button as buttons, modal, text_input};

/// The section's title (`section_registry/SharedDescriptors.ts:785`).
pub const SECURITY: &str = msg!("Security");
/// `TWO_FACTOR_AUTHENTICATION_DESCRIPTOR` (`i18n/utils/CommonMessageDescriptors.ts:448`).
pub const TWO_FACTOR_AUTHENTICATION: &str = msg!("Two-factor authentication");
/// `SecurityTab.tsx:98`.
pub const TWO_FACTOR_DESCRIPTION: &str =
    msg!("Ask for a second step after your password when you sign in.");
/// `SecurityTab.tsx:335`.
pub const AUTHENTICATOR_APP: &str = msg!("Authenticator app");
/// `SecurityTab.tsx:309`: the authenticator app is on.
pub const AUTHENTICATOR_ON: &str =
    msg!("Codes from your authenticator app are your second step when you sign in.");
/// `SecurityTab.tsx:311`: it is off.
pub const AUTHENTICATOR_OFF: &str =
    msg!("Use an authenticator app to generate codes for two-factor authentication");
/// `SecurityTab.tsx:353`.
pub const TURN_OFF: &str = msg!("Turn off");
/// `SecurityTab.tsx:372`.
pub const SET_UP: &str = msg!("Set up");
/// `SecurityTab.tsx:378`.
pub const BACKUP_CODES: &str = msg!("Backup codes");
/// `SecurityTab.tsx:379`.
pub const BACKUP_CODES_DESCRIPTION: &str =
    msg!("View and manage your backup codes for account recovery");
/// `SecurityTab.tsx:397`.
pub const VIEW_CODES: &str = msg!("View codes");
/// `SecurityTab.tsx:403`.
pub const PASSKEYS: &str = msg!("Passkeys");
/// `SecurityTab.tsx:408`.
pub const PASSKEYS_DESCRIPTION: &str = msg!("Use passkeys to sign in without a password");
/// `SecurityTab.tsx:426`.
pub const NO_PASSKEYS: &str =
    msg!("No passkeys yet. Add one to sign in with your fingerprint, face or a security key.");
/// `SecurityTab.tsx:457`.
pub const RENAME: &str = msg!("Rename");
/// `SecurityTab.tsx:466`.
pub const DELETE: &str = msg!("Delete");
/// `SecurityTab.tsx:94`.
pub const APPS_AND_DEVICES: &str = msg!("Apps and devices");
/// `SecurityTab.tsx:129`.
pub const APPS_AND_DEVICES_DESCRIPTION: &str =
    msg!("Manage apps and devices with access to your account");
/// `AUTHORIZED_APPS_DESCRIPTOR` (`section_registry/SharedDescriptors.ts:734`).
pub const AUTHORIZED_APPS: &str = msg!("Authorized apps");
/// `SecurityTab.tsx:133`.
pub const AUTHORIZED_APPS_DESCRIPTION: &str = msg!("Review apps that can access your account.");
/// `DEVICES_DESCRIPTOR` (`section_registry/SharedDescriptors.ts:703`).
pub const DEVICES: &str = msg!("Devices");
/// `SecurityTab.tsx:137`.
pub const DEVICES_DESCRIPTION: &str =
    msg!("Review signed-in devices and sign out of sessions you don't recognize.");
/// `SecurityTab.tsx:504,521`.
pub const MANAGE: &str = msg!("Manage");
/// The passkey list could not be fetched (`NETWORK_ERROR_DESCRIPTOR`, `tabs/DevicesTab.tsx:52`).
pub const NETWORK_ERROR: &str = msg!("Network error");
/// `TRY_AGAIN_DESCRIPTOR` (`i18n/utils/CommonMessageDescriptors.ts:76`).
pub const TRY_AGAIN: &str = msg!("Try again");
/// `DELETE_PASSKEY_DESCRIPTOR` (`SecurityTab.tsx:48`): the confirm's title and button.
pub const DELETE_PASSKEY: &str = msg!("Delete passkey");
/// `SecurityTab.tsx:252`: the confirm without the passkey's name.
pub const DELETE_THIS_PASSKEY: &str = msg!("Are you sure you want to delete this passkey?");
/// `SecurityTab.tsx:261-262`: deleting the last passkey while the authenticator app is a
/// second factor too.
pub const LAST_PASSKEY_WITH_TOTP: &str = msg!(
    "This is your last passkey. Once it's gone you won't be able to use a passkey as your second factor."
);
/// `SecurityTab.tsx:266-267`: deleting the last passkey while passkeys are the only second
/// factor.
pub const LAST_PASSKEY_ONLY_FACTOR: &str = msg!(
    "This is your last passkey and passkeys are your second factor. Deleting it turns off two-factor authentication for your account, and your current backup codes will stop working."
);
/// `.warningText { margin-top: 0.25rem; font-size: 0.875rem }` (`SecurityTab.module.css:3-7`).
const WARNING_GAP: f32 = 4.0;
const WARNING_SIZE: f32 = 14.0;
const WARNING_LINE: f32 = 20.0;
/// `PasskeyNameModal.tsx:21`.
pub const NAME_PASSKEY: &str = msg!("Name passkey");
/// `PasskeyNameModal.tsx:25`.
pub const PASSKEY_NAME: &str = msg!("Passkey name");
/// `PasskeyNameModal.tsx:29`.
pub const PASSKEY_NAME_PLACEHOLDER: &str = msg!("e.g., YubiKey, iPhone, work computer");
/// `CANCEL_DESCRIPTOR` (`i18n/utils/CommonMessageDescriptors.ts:104`).
pub const CANCEL: &str = msg!("Cancel");
/// `CONTINUE_DESCRIPTOR` (`i18n/utils/CommonMessageDescriptors.ts:740`).
pub const CONTINUE: &str = msg!("Continue");
/// `PasskeyNameModal.tsx:96`.
pub const SAVE: &str = msg!("Save");

/// The rename field's widget id.
pub const PASSKEY_NAME_ID: &str = "passkey-name-field";

/// `.card { border-radius: 0.75rem }`.
const CARD_RADIUS: f32 = 12.0;
/// `.title { font-size: 0.9375rem; line-height: 1.3 }`.
const CARD_TITLE_SIZE: f32 = 15.0;
const CARD_TITLE_LINE: f32 = 19.5;
/// `.description`, `.rowDescription`, `.emptyRow { font-size: 0.8125rem; line-height: 1.4 }`.
const SMALL_TEXT: f32 = 13.0;
const SMALL_LINE: f32 = 18.2;
/// `.rowLabel { font-size: 0.875rem; font-weight: 500 }`.
const ROW_LABEL_SIZE: f32 = 14.0;
/// `Button small`: `height: 2.125rem; padding: 0.375rem 0.625rem`.
pub(crate) const SMALL_BUTTON: f32 = 34.0;
const SMALL_BUTTON_PADDING: [f32; 2] = [6.0, 10.0];

/// What the user did on the Security section, Devices, Authorized apps or their modals.
/// `Debug` prints no code, name or id.
#[derive(Clone, PartialEq)]
pub enum Message {
    /// "Set up" (authenticator app).
    SetUpTotp,
    /// "Turn off" (authenticator app).
    TurnOffTotp,
    /// "View codes".
    ViewBackupCodes,
    /// "Try again" on the passkey list.
    RetryPasskeys,
    /// "Rename" on a passkey.
    RenamePasskey(Private<String>),
    /// "Delete" on a passkey.
    DeletePasskey(Private<String>),
    /// The rename field's new text.
    PasskeyNameInput(String),
    /// "Save" in the rename modal, or Enter.
    SavePasskeyName,
    /// "Cancel", the X, Escape or the backdrop of the rename modal.
    CancelRename,
    /// "Delete passkey" in its confirm.
    ConfirmDeletePasskey,
    /// "Cancel" in that confirm.
    CancelDeletePasskey,
    /// "Manage" on "Authorized apps" or "Devices".
    Manage(SettingsTab),
    /// The authenticator app's modals.
    Totp(totp_modal::Message),
    /// The backup codes modal and its regenerate confirm.
    BackupCodes(backup_codes_modal::Message),
    /// The Devices page and its modals.
    Devices(devices::Message),
    /// The Authorized apps page and its modals.
    Apps(authorized_apps::Message),
}

impl fmt::Debug for Message {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::SetUpTotp => f.write_str("SetUpTotp"),
            Self::TurnOffTotp => f.write_str("TurnOffTotp"),
            Self::ViewBackupCodes => f.write_str("ViewBackupCodes"),
            Self::RetryPasskeys => f.write_str("RetryPasskeys"),
            Self::RenamePasskey(_) => f.write_str("RenamePasskey(..)"),
            Self::DeletePasskey(_) => f.write_str("DeletePasskey(..)"),
            Self::PasskeyNameInput(_) => f.write_str("PasskeyNameInput(..)"),
            Self::SavePasskeyName => f.write_str("SavePasskeyName"),
            Self::CancelRename => f.write_str("CancelRename"),
            Self::ConfirmDeletePasskey => f.write_str("ConfirmDeletePasskey"),
            Self::CancelDeletePasskey => f.write_str("CancelDeletePasskey"),
            Self::Manage(tab) => f.debug_tuple("Manage").field(tab).finish(),
            Self::Totp(message) => f.debug_tuple("Totp").field(message).finish(),
            Self::BackupCodes(message) => f.debug_tuple("BackupCodes").field(message).finish(),
            Self::Devices(message) => f.debug_tuple("Devices").field(message).finish(),
            Self::Apps(message) => f.debug_tuple("Apps").field(message).finish(),
        }
    }
}

/// What the section keeps while a modal is open: the code typed (a secret), a passkey's new
/// name, the device or application whose details are open. Each is dropped by [`sync`] as
/// soon as its modal closes; leaving the tab drops them all. `Debug` is the name only.
#[derive(Clone, Default)]
pub struct State {
    /// The authenticator modal's field, and which modal it was typed in (`true`: set-up).
    pub(crate) code: Option<(bool, SecretString)>,
    /// The rename modal's field.
    pub(crate) passkey_name: Option<String>,
    /// The device whose "Device details" are open, by hash.
    pub(crate) details: Option<Private<String>>,
    /// The application whose permissions are open.
    pub(crate) permissions: Option<Snowflake>,
}

impl State {
    /// The code typed in the open authenticator modal (`""` when none).
    #[must_use]
    pub fn code(&self) -> &str {
        self.code
            .as_ref()
            .map_or("", |(_, code)| code.expose_secret())
    }

    /// The name typed in the open rename modal (`""` when none).
    #[must_use]
    pub fn passkey_name(&self) -> &str {
        self.passkey_name.as_deref().unwrap_or("")
    }

    /// Whether nothing is kept: no field text, no details open.
    #[must_use]
    pub fn is_empty(&self) -> bool {
        self.code.is_none()
            && self.passkey_name.is_none()
            && self.details.is_none()
            && self.permissions.is_none()
    }
}

impl fmt::Debug for State {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str("security::State")
    }
}

impl PartialEq for State {
    fn eq(&self, other: &Self) -> bool {
        let code = |state: &Self| {
            state
                .code
                .as_ref()
                .map(|(setup, code)| (*setup, code.expose_secret().to_owned()))
        };
        code(self) == code(other)
            && self.passkey_name == other.passkey_name
            && self.details == other.details
            && self.permissions == other.permissions
    }
}

/// Takes in a new snapshot of the store: what a field or a details modal held is dropped
/// once the store no longer has its modal, or its device or application.
pub fn sync(state: &mut State, app: &App) {
    use flaxative_core::settings::security::TotpModal;
    let security = &app.user_settings.security;
    let open = security
        .totp
        .as_ref()
        .map(|modal| matches!(modal, TotpModal::Setup(_)));
    if open.is_none() || state.code.as_ref().map(|(setup, _)| *setup) != open {
        state.code = None;
    }
    if security.passkey_rename.is_none() {
        state.passkey_name = None;
    }
    let still_listed = |hash: &Private<String>| {
        security
            .sessions
            .value
            .iter()
            .flatten()
            .any(|session| session.id_hash == hash.0)
    };
    if !state.details.as_ref().is_some_and(still_listed) {
        state.details = None;
    }
    let app_listed = |id: &Snowflake| {
        security
            .authorizations
            .value
            .iter()
            .flatten()
            .any(|authorization| authorization.application.id == *id)
    };
    if !state.permissions.as_ref().is_some_and(app_listed) {
        state.permissions = None;
    }
}

fn act(action: SecurityAction) -> Outcome {
    Outcome::Action(UserAction::Settings(
        flaxative_core::settings::SettingsAction::Security(action),
    ))
}

/// Turns a message into what the shell has to do: a `SecurityAction` for the store, a tab
/// to open, a text for the clipboard (only on "Copy"), or what [`State`] keeps.
pub fn update(state: &mut State, message: Message, app: &App) -> Outcome {
    match message {
        Message::SetUpTotp => act(SecurityAction::OpenTotpSetup),
        Message::TurnOffTotp => act(SecurityAction::OpenTotpDisable),
        Message::ViewBackupCodes => act(SecurityAction::ViewBackupCodes),
        Message::RetryPasskeys => act(SecurityAction::RefreshPasskeys),
        Message::RenamePasskey(id) => {
            state.passkey_name = Some(String::new());
            act(SecurityAction::RenamePasskey(id))
        }
        Message::DeletePasskey(id) => act(SecurityAction::DeletePasskey(id)),
        Message::PasskeyNameInput(name) => {
            if app.user_settings.security.passkey_rename.is_some() {
                state.passkey_name = Some(name);
            }
            Outcome::None
        }
        Message::SavePasskeyName => match app.user_settings.security.passkey_rename.as_ref() {
            Some(rename) if !rename.submitting() => act(SecurityAction::SubmitPasskeyName(
                Private(state.passkey_name().to_owned()),
            )),
            _ => Outcome::None,
        },
        Message::CancelRename => {
            state.passkey_name = None;
            act(SecurityAction::CancelRenamePasskey)
        }
        Message::ConfirmDeletePasskey => act(SecurityAction::ConfirmDeletePasskey),
        Message::CancelDeletePasskey => act(SecurityAction::CancelDeletePasskey),
        Message::Manage(tab) => super::update(super::Message::SelectTab(tab), app),
        Message::Totp(message) => totp_modal::update(state, message, app),
        Message::BackupCodes(message) => backup_codes_modal::update(message, app),
        Message::Devices(message) => devices::update(state, message, app),
        Message::Apps(message) => authorized_apps::update(state, message, app),
    }
}

/// One passkey of the list: its name and when it was added and last used.
#[derive(Clone, PartialEq, Eq)]
pub struct PasskeyRow {
    pub id: Private<String>,
    pub name: String,
    /// "Added …, last used …" or "Added …, never used".
    pub description: String,
}

impl fmt::Debug for PasskeyRow {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str("PasskeyRow")
    }
}

/// What the section shows.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct SecurityModel {
    /// The authenticator app is on: "Turn off" in place of "Set up".
    pub totp_on: bool,
    /// The "Backup codes" row is shown: any second factor (`hasAnyMfa`).
    pub backup_codes: bool,
    /// Deleting the only passkey warns with this text (`isLastPasskeyWithMfa`).
    pub last_passkey_warning: Option<&'static str>,
    pub passkeys: Vec<PasskeyRow>,
    /// The passkey list is on its way and none was listed yet.
    pub passkeys_loading: bool,
    /// The passkey list could not be fetched: "Try again".
    pub passkeys_failed: bool,
}

/// `getRelativeDateString` of `at`, as the store's clock, zone and time settings write it.
pub(crate) fn relative_date(app: &App, at: fluxer_proto::Timestamp) -> String {
    flaxative_core::time::format::relative_date(
        at.as_offset_date_time(),
        app.notif_settings.now().as_offset_date_time(),
        app.utc_offset(),
        flaxative_core::selectors::settings_pages::time_settings(app),
    )
}

/// The section's model; `None` while logged out.
#[must_use]
pub fn model(app: &App) -> Option<SecurityModel> {
    let page = flaxative_core::selectors::settings_pages::security_page(app)?;
    let passkeys = page
        .passkeys
        .iter()
        .map(|passkey| {
            let added = relative_date(app, passkey.created_at);
            // `SecurityTab.tsx:441-445`.
            let description = match passkey.last_used_at {
                Some(used) => tf!(
                    msg!("Added {createdDate}, last used {lastUsedDate}"),
                    createdDate = added,
                    lastUsedDate = relative_date(app, used)
                ),
                None => tf!(msg!("Added {createdDate}, never used"), createdDate = added),
            };
            PasskeyRow {
                id: Private(passkey.id.clone()),
                name: passkey.name.clone(),
                description,
            }
        })
        .collect::<Vec<_>>();
    Some(SecurityModel {
        totp_on: page.totp_on,
        // `hasAnyMfa`: the authenticator app or passkeys (the passkey second factor is turned
        // on in the web app only, spec §15 D2).
        backup_codes: page.any_mfa,
        last_passkey_warning: last_passkey_warning(&page),
        passkeys_loading: page.passkeys_loading && passkeys.is_empty(),
        passkeys_failed: page.passkeys_failed,
        passkeys,
    })
}

/// The warning of the last passkey's delete confirm (`SecurityTab.tsx:254-270`).
fn last_passkey_warning(
    page: &flaxative_core::selectors::settings_pages::SecurityPage,
) -> Option<&'static str> {
    page.last_passkey_mfa.then_some(if page.totp_on {
        LAST_PASSKEY_WITH_TOTP
    } else {
        LAST_PASSKEY_ONLY_FACTOR
    })
}

/// The kind of a small button (`Button small`, its variant).
#[derive(Clone, Copy)]
pub(crate) enum Kind {
    Primary,
    Secondary,
    Ghost,
    Danger,
}

/// `Button small` with `label`, fit to its text; disabled without `on_press`.
pub(crate) fn small_button<'a, M: Clone + 'a>(
    label: &str,
    kind: Kind,
    on_press: Option<M>,
) -> Element<'a, M> {
    let style = match kind {
        Kind::Primary => palette::button::primary,
        Kind::Secondary => palette::button::secondary,
        Kind::Ghost => palette::button::ghost,
        Kind::Danger => palette::button::danger,
    };
    buttons::secondary(label)
        .style(style)
        .width(Length::Shrink)
        .height(SMALL_BUTTON)
        .padding(SMALL_BUTTON_PADDING)
        .on_press_maybe(on_press)
        .into()
}

/// A text of 13 px in `pick`'s colour.
fn small_text<'a, M: 'a>(content: String, pick: fn(&Theme) -> Color) -> Element<'a, M> {
    text(content)
        .size(SMALL_TEXT)
        .line_height(LineHeight::Absolute(Pixels(SMALL_LINE)))
        .style(move |theme: &Theme| text::Style {
            color: Some(pick(theme)),
        })
        .into()
}

/// `AccountSecurityCard`: the title and its description over the rows, each row under a
/// 1 px line.
pub(crate) fn card<'a, M: 'a>(
    title: &str,
    description: Option<&str>,
    rows: Vec<Element<'a, M>>,
) -> Element<'a, M> {
    let spacing = DARK.spacing;
    let header = Column::new()
        .push(
            text(title.to_owned())
                .size(CARD_TITLE_SIZE)
                .line_height(LineHeight::Absolute(Pixels(CARD_TITLE_LINE)))
                .font(FONT_SANS_SEMIBOLD),
        )
        .push(description.map(|description| {
            small_text(description.to_owned(), |theme| theme.colors().text_tertiary)
        }))
        .spacing(spacing.s1)
        .width(Fill);
    let mut body = Column::new().push(container(header).padding(spacing.s4).width(Fill));
    for row in rows {
        body = body.push(super::border()).push(row);
    }
    container(body)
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

/// `AccountSecurityRow`: the label and its description on the left, the buttons on the
/// right.
pub(crate) fn card_row<'a, M: 'a>(
    label: String,
    description: Option<String>,
    actions: Vec<Element<'a, M>>,
) -> Element<'a, M> {
    let spacing = DARK.spacing;
    let words =
        Column::new()
            .push(
                text(label)
                    .size(ROW_LABEL_SIZE)
                    .font(FONT_SANS_MEDIUM)
                    .style(palette::text::default),
            )
            .push(description.map(|description| {
                small_text(description, |theme| theme.colors().text_primary_muted)
            }))
            .spacing(2.0)
            .width(Fill);
    container(
        row![words, Row::with_children(actions).spacing(spacing.s2)]
            .spacing(spacing.s4)
            .align_y(Center),
    )
    .padding(Padding {
        top: spacing.s3,
        bottom: spacing.s3,
        left: spacing.s4,
        right: spacing.s4,
    })
    .width(Fill)
    .into()
}

/// `AccountSecurityEmptyRow`: one muted sentence.
pub(crate) fn note_row<'a, M: 'a>(sentence: &str) -> Element<'a, M> {
    let spacing = DARK.spacing;
    container(small_text(sentence.to_owned(), |theme| {
        theme.colors().text_primary_muted
    }))
    .padding(Padding {
        top: spacing.s3,
        bottom: spacing.s3,
        left: spacing.s4,
        right: spacing.s4,
    })
    .width(Fill)
    .into()
}

/// Draws the section.
pub fn view<'a>(model: &SecurityModel) -> Element<'a, Message> {
    let spacing = DARK.spacing;
    // "Two-factor authentication".
    let authenticator = if model.totp_on {
        card_row(
            t(AUTHENTICATOR_APP).to_owned(),
            Some(t(AUTHENTICATOR_ON).to_owned()),
            vec![small_button(
                t(TURN_OFF),
                Kind::Secondary,
                Some(Message::TurnOffTotp),
            )],
        )
    } else {
        card_row(
            t(AUTHENTICATOR_APP).to_owned(),
            Some(t(AUTHENTICATOR_OFF).to_owned()),
            vec![small_button(
                t(SET_UP),
                Kind::Primary,
                Some(Message::SetUpTotp),
            )],
        )
    };
    let mut two_factor = vec![authenticator];
    if model.backup_codes {
        two_factor.push(card_row(
            t(BACKUP_CODES).to_owned(),
            Some(t(BACKUP_CODES_DESCRIPTION).to_owned()),
            vec![small_button(
                t(VIEW_CODES),
                Kind::Secondary,
                Some(Message::ViewBackupCodes),
            )],
        ));
    }
    // "Passkeys": the list, then the sentence in place of "Add passkey".
    let mut passkeys: Vec<Element<'a, Message>> = Vec::new();
    if model.passkeys_failed && model.passkeys.is_empty() {
        passkeys.push(card_row(
            t(NETWORK_ERROR).to_owned(),
            None,
            vec![small_button(
                t(TRY_AGAIN),
                Kind::Secondary,
                Some(Message::RetryPasskeys),
            )],
        ));
    } else if model.passkeys.is_empty() && !model.passkeys_loading {
        passkeys.push(note_row(t(NO_PASSKEYS)));
    }
    for passkey in &model.passkeys {
        passkeys.push(card_row(
            passkey.name.clone(),
            Some(passkey.description.clone()),
            vec![
                small_button(
                    t(RENAME),
                    Kind::Secondary,
                    Some(Message::RenamePasskey(passkey.id.clone())),
                ),
                small_button(
                    t(DELETE),
                    Kind::Ghost,
                    Some(Message::DeletePasskey(passkey.id.clone())),
                ),
            ],
        ));
    }
    passkeys.push(note_row(t(
        flaxative_core::settings::security::ADD_PASSKEYS_IN_WEB_APP,
    )));
    // "Apps and devices": the "Manage" rows.
    let access = vec![
        card_row(
            t(AUTHORIZED_APPS).to_owned(),
            Some(t(AUTHORIZED_APPS_DESCRIPTION).to_owned()),
            vec![small_button(
                t(MANAGE),
                Kind::Secondary,
                Some(Message::Manage(SettingsTab::AuthorizedApps)),
            )],
        ),
        card_row(
            t(DEVICES).to_owned(),
            Some(t(DEVICES_DESCRIPTION).to_owned()),
            vec![small_button(
                t(MANAGE),
                Kind::Secondary,
                Some(Message::Manage(SettingsTab::Devices)),
            )],
        ),
    ];
    let content = column![
        card(
            t(TWO_FACTOR_AUTHENTICATION),
            Some(t(TWO_FACTOR_DESCRIPTION)),
            two_factor
        ),
        card(t(PASSKEYS), Some(t(PASSKEYS_DESCRIPTION)), passkeys),
        card(
            t(APPS_AND_DEVICES),
            Some(t(APPS_AND_DEVICES_DESCRIPTION)),
            access
        ),
    ]
    .spacing(spacing.s4)
    .width(Fill);
    section(t(SECURITY), None, Some(content.into()))
}

/// A confirm card: `title`, `description`, "Cancel" and the `confirm` button, which spins
/// while `submitting`.
pub(crate) fn confirm_card<'a, M: Clone + 'a>(
    title: &str,
    description: String,
    confirm: (&str, Kind),
    submitting: bool,
    messages: (M, M),
) -> Element<'a, M> {
    let (on_confirm, on_cancel) = messages;
    let cancel = buttons::secondary(t(CANCEL))
        .width(Length::Shrink)
        .on_press(on_cancel.clone());
    let submit = submit_button(confirm.0, confirm.1, submitting, Some(on_confirm));
    modal::card(
        title,
        Some(on_cancel),
        modal::description(description),
        vec![cancel.into(), submit],
        modal::SMALL,
    )
}

/// A footer button: `label` in `kind`'s colours, the spinner over it while `submitting`
/// (`Button submitting`: the label kept for the width but hidden, the button not answering).
pub(crate) fn submit_button<'a, M: Clone + 'a>(
    label: &str,
    kind: Kind,
    submitting: bool,
    on_press: Option<M>,
) -> Element<'a, M> {
    let style = match kind {
        Kind::Primary | Kind::Ghost => palette::button::primary,
        Kind::Secondary => palette::button::secondary,
        Kind::Danger => palette::button::danger,
    };
    if submitting {
        return stack![
            buttons::primary(label)
                .width(Length::Shrink)
                .style(move |theme: &Theme, _| button::Style {
                    text_color: Color::TRANSPARENT,
                    ..style(theme, button::Status::Active)
                }),
            container(crate::screens::entity_settings::bar::spinner()).center(Fill),
        ]
        .into();
    }
    buttons::primary(label)
        .width(Length::Shrink)
        .style(style)
        .on_press_maybe(on_press)
        .into()
}

/// `base` with the open modal of the section, Devices or Authorized apps over it: the
/// authenticator's, the backup codes (and their regenerate confirm), a passkey's rename or
/// delete, a sign-out or revoke confirm, a device's details, an application's permissions.
pub fn over<'a, M: Clone + 'a>(
    base: Element<'a, M>,
    app: &App,
    state: &State,
    wrap: impl Fn(Message) -> M + Clone + 'a,
) -> Element<'a, M> {
    let security = &app.user_settings.security;
    if let Some(modal) = totp_modal::model(app, state) {
        let close = wrap(Message::Totp(totp_modal::Message::Close));
        let wrap = wrap.clone();
        return crate::screens::main::screenshare::picker::on_escape_first(
            modal::over(
                base,
                totp_modal::view(&modal).map(move |message| wrap(Message::Totp(message))),
                close.clone(),
            ),
            close,
        );
    }
    if let Some(codes) = backup_codes_modal::model(app) {
        let close = wrap(Message::BackupCodes(backup_codes_modal::Message::Close));
        let inner = wrap.clone();
        let card = backup_codes_modal::view(&codes)
            .map(move |message| inner(Message::BackupCodes(message)));
        let screen = modal::over(base, card, close);
        if codes.regenerate_confirm {
            let inner = wrap.clone();
            return modal::over(
                screen,
                backup_codes_modal::regenerate_view(codes.pending)
                    .map(move |message| inner(Message::BackupCodes(message))),
                wrap(Message::BackupCodes(
                    backup_codes_modal::Message::CancelRegenerate,
                )),
            );
        }
        return screen;
    }
    if let Some(rename) = security.passkey_rename.as_ref() {
        let close = wrap(Message::CancelRename);
        let inner = wrap.clone();
        let card = rename_view(
            state.passkey_name(),
            rename.error.clone(),
            rename.submitting(),
        )
        .map(inner);
        return crate::screens::main::screenshare::picker::on_escape_first(
            modal::over(base, card, close.clone()),
            close,
        );
    }
    if let Some(delete) = security.passkey_delete.as_ref() {
        let name = security
            .passkeys
            .value
            .iter()
            .flatten()
            .find(|passkey| passkey.id == delete.id.0)
            .map(|passkey| passkey.name.clone());
        // `SecurityTab.tsx:243-252`.
        let description = name.map_or_else(
            || t(DELETE_THIS_PASSKEY).to_owned(),
            |name| {
                tf!(
                    msg!("Are you sure you want to delete the passkey <0>{0}</0>?"),
                    0 = name
                )
            },
        );
        let warning = flaxative_core::selectors::settings_pages::security_page(app)
            .as_ref()
            .and_then(last_passkey_warning);
        let inner = wrap.clone();
        let card = delete_passkey_view(description, warning, delete.submitting).map(inner);
        return modal::over(base, card, wrap(Message::CancelDeletePasskey));
    }
    let base = devices::over(base, app, state, {
        let wrap = wrap.clone();
        move |message| wrap(Message::Devices(message))
    });
    authorized_apps::over(base, app, state, move |message| {
        wrap(Message::Apps(message))
    })
}

/// "Delete passkey" (`SecurityTab.tsx:234-286`): the question, the last passkey's warning
/// under it in `--alert-warning-color`, "Cancel" and the danger "Delete passkey".
fn delete_passkey_view<'a>(
    description: String,
    warning: Option<&'static str>,
    submitting: bool,
) -> Element<'a, Message> {
    let mut content = Column::new()
        .spacing(WARNING_GAP)
        .push(modal::description(description));
    if let Some(warning) = warning {
        content = content.push(
            text(t(warning))
                .size(WARNING_SIZE)
                .line_height(LineHeight::Absolute(Pixels(WARNING_LINE)))
                .style(|theme: &Theme| text::Style {
                    color: Some(theme.colors().alert_warning_color),
                }),
        );
    }
    let cancel = buttons::secondary(t(CANCEL))
        .width(Length::Shrink)
        .on_press(Message::CancelDeletePasskey);
    let submit = submit_button(
        t(DELETE_PASSKEY),
        Kind::Danger,
        submitting,
        Some(Message::ConfirmDeletePasskey),
    );
    modal::card(
        t(DELETE_PASSKEY),
        Some(Message::CancelDeletePasskey),
        content.into(),
        vec![cancel.into(), submit],
        modal::SMALL,
    )
}

/// "Name passkey" (`PasskeyNameModal.tsx`): the field, its error, "Cancel" and "Save".
fn rename_view<'a>(name: &str, error: Option<String>, submitting: bool) -> Element<'a, Message> {
    let mut input = text_input::input(t(PASSKEY_NAME_PLACEHOLDER), name).id(PASSKEY_NAME_ID);
    if !submitting {
        input = input
            .on_input(Message::PasskeyNameInput)
            .on_submit(Message::SavePasskeyName);
    }
    let field = text_input::field(t(PASSKEY_NAME), input, error);
    let cancel = buttons::secondary(t(CANCEL))
        .width(Length::Shrink)
        .on_press(Message::CancelRename);
    let save = submit_button(
        t(SAVE),
        Kind::Primary,
        submitting,
        Some(Message::SavePasskeyName),
    );
    modal::card(
        t(NAME_PASSKEY),
        Some(Message::CancelRename),
        column![field, space().height(0)].into(),
        vec![cancel.into(), save],
        modal::SMALL,
    )
}
