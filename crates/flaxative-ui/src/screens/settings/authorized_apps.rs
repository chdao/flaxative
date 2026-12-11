//! Settings → Authorized apps (Settings spec §8.7, row 35): `fork:fluxer_app/src/features/
//! user/components/modals/tabs/AuthorizedAppsTab.{tsx,module.css}`, drawn from the store's
//! list (`app.user_settings.security.authorizations`, fetched when the page opens).
//!
//! A card per application: the placeholder icon, its name, "Authorized on …", "View
//! permissions" (the scopes with the original's descriptions, `AppConstants.ts:13-31`) and
//! "Revoke access". The Shift+X selection mode is tick boxes (spec §15 D9): with some
//! ticked, "Revoke N apps", else "Revoke all apps". Every revoke asks first; there is no
//! identity check on this route.
//!
//! An application's name is personal data: the types holding one debug as their name.

use std::fmt;

use flaxative_core::settings::security::SecurityAction;
use flaxative_core::{App, UserAction};
use flaxative_i18n::{msg, t, tf};
use fluxer_proto::Snowflake;
use iced::widget::text::LineHeight;
use iced::widget::{Column, checkbox, column, container, text};
use iced::{Fill, Pixels, border};

use super::Outcome;
use super::devices::{card_title, icon_button, list_card, round_icon};
use super::security::{CONTINUE, Kind, State, TRY_AGAIN, confirm_card, small_button};
use crate::Element;
use crate::theme::fonts::FONT_MONO;
use crate::theme::icons::IconName;
use crate::theme::{DARK, Theme, palette};
use crate::widgets::modal;

/// `FAILED_TO_LOAD_AUTHORIZED_APPLICATIONS_DESCRIPTOR` (`AuthorizedAppsTab.tsx:42`).
pub const FAILED_TO_LOAD: &str = msg!("Failed to load authorized applications");
/// `AuthorizedAppsTab.tsx:429`.
pub const NO_AUTHORIZED_APPLICATIONS: &str = msg!("No authorized applications");
/// `AuthorizedAppsTab.tsx:430`.
pub const NONE_AUTHORIZED: &str =
    msg!("You haven't authorized any applications to access your account.");
/// `VIEW_PERMISSIONS_DESCRIPTOR` (`AuthorizedAppsTab.tsx:47`).
pub const VIEW_PERMISSIONS: &str = msg!("View permissions");
/// `REVOKE_ACCESS_DESCRIPTOR` (`AuthorizedAppsTab.tsx:51`).
pub const REVOKE_ACCESS: &str = msg!("Revoke access");
/// `REVOKE_ALL_APPS_DESCRIPTOR` (`AuthorizedAppsTab.tsx:59`).
pub const REVOKE_ALL_APPS: &str = msg!("Revoke all apps");

/// `REVOKE_SELECTED_APPS_DESCRIPTOR` (`AuthorizedAppsTab.tsx:55`) and the revoke modal's
/// title (`:121-127`): "Revoke 1 app", "Revoke 2 apps".
#[must_use]
pub fn revoke_n(count: usize) -> String {
    tf!(
        msg!("{count, plural, one {Revoke # app} other {Revoke # apps}}"),
        count = count
    )
}

/// The revoke modal's text (`AuthorizedAppsTab.tsx:151-160`).
#[must_use]
pub fn revoke_description(count: usize) -> String {
    tf!(
        msg!(
            "This will revoke access for the selected {appCount, plural, one {application} other {applications}}. They will no longer be able to access your account."
        ),
        appCount = count
    )
}

/// `getOAuth2ScopeDescription` (`app/constants/AppConstants.ts:13-31,44-56`): the
/// original's description of a scope; `None` for one it does not describe (the modal then
/// shows the scope's name, as there).
#[must_use]
pub fn scope_description(scope: &str) -> Option<&'static str> {
    Some(match scope {
        "identify" => t(msg!(
            "Access your basic profile information (username, avatar, etc.)"
        )),
        "email" => t(msg!("View your email address")),
        "guilds" => t(msg!("View the communities you are a member of")),
        "connections" => t(msg!("View your connected accounts")),
        "bot" => t(msg!("Add a bot to a community with requested permissions")),
        _ => return None,
    })
}

/// `.appList { gap: 0.5rem }`.
const LIST_GAP: f32 = 8.0;
/// `.scopeList { gap: var(--spacing-2) }`, `.scopeTag { gap: 0.125rem; padding:
/// var(--spacing-2); border-radius: 0.375rem }`, its two lines 0.75rem / 1rem.
const SCOPE_GAP: f32 = 2.0;
const SCOPE_RADIUS: f32 = 6.0;
const SCOPE_SIZE: f32 = 12.0;
const SCOPE_LINE: f32 = 16.0;

/// What the user did on the page or its modals.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Message {
    /// "Try again".
    Retry,
    /// An application's tick box.
    Toggle(Snowflake),
    /// "Revoke access" on one application.
    Revoke(Snowflake),
    /// "View permissions".
    Permissions(Snowflake),
    /// The permissions modal's X, Escape, the backdrop.
    ClosePermissions,
    /// "Revoke N apps".
    RevokeSelected,
    /// "Revoke all apps".
    RevokeAll,
    /// "Continue" in the revoke confirm.
    ConfirmRevoke,
    /// "Cancel" in it.
    CancelRevoke,
}

fn security(action: SecurityAction) -> Outcome {
    Outcome::Action(UserAction::Settings(
        flaxative_core::settings::SettingsAction::Security(action),
    ))
}

/// Turns a message into what the shell has to do.
pub fn update(state: &mut State, message: Message, _app: &App) -> Outcome {
    match message {
        Message::Retry => security(SecurityAction::RefreshAuthorizations),
        Message::Toggle(id) => security(SecurityAction::ToggleApp(id)),
        Message::Revoke(id) => security(SecurityAction::RevokeApp(id)),
        Message::Permissions(id) => {
            state.permissions = Some(id);
            Outcome::None
        }
        Message::ClosePermissions => {
            state.permissions = None;
            Outcome::None
        }
        Message::RevokeSelected => security(SecurityAction::RevokeSelectedApps),
        Message::RevokeAll => security(SecurityAction::RevokeAllApps),
        Message::ConfirmRevoke => security(SecurityAction::ConfirmRevoke),
        Message::CancelRevoke => security(SecurityAction::CancelRevoke),
    }
}

/// One application as the page shows it. `Debug` is the name only.
#[derive(Clone, PartialEq, Eq)]
pub struct AppRow {
    pub id: Snowflake,
    pub name: String,
    /// "Authorized on Sep 15, 2026".
    pub authorized_on: String,
    pub selected: bool,
}

impl fmt::Debug for AppRow {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str("AppRow")
    }
}

/// What the page shows.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct AppsModel {
    pub apps: Vec<AppRow>,
    pub selected: usize,
    /// The spinner: the list is on its way and nothing is listed yet.
    pub loading: bool,
    /// The list could not be fetched: the error slate with "Try again".
    pub failed: bool,
}

/// The page's model.
#[must_use]
pub fn model(app: &App) -> AppsModel {
    let security = &app.user_settings.security;
    let fetched = &security.authorizations;
    let settings = flaxative_core::selectors::settings_pages::time_settings(app);
    let apps: Vec<AppRow> = fetched
        .value
        .iter()
        .flatten()
        .map(|authorization| {
            let id = authorization.application.id;
            AppRow {
                id,
                name: authorization.application.name.clone(),
                // `getFormattedShortDate` (`AuthorizedAppsTab.tsx:71-73,254`).
                authorized_on: tf!(
                    msg!("Authorized on {authorizedOn}"),
                    authorizedOn = flaxative_core::time::format::short_date(
                        authorization.authorized_at.as_offset_date_time(),
                        app.utc_offset(),
                        settings,
                    )
                ),
                selected: security.selected_apps.contains(&id),
            }
        })
        .collect();
    AppsModel {
        selected: security.selected_apps.len(),
        loading: fetched.loading() && fetched.value.is_none(),
        failed: fetched.failed && fetched.value.is_none(),
        apps,
    }
}

fn app_card<'a>(row: &AppRow) -> Element<'a, Message> {
    let id = row.id;
    list_card(
        round_icon(IconName::AppWindow),
        card_title(row.name.clone()),
        Some(row.authorized_on.clone()),
        vec![
            icon_button(IconName::Info, Message::Permissions(id)),
            icon_button(IconName::X, Message::Revoke(id)),
            checkbox(row.selected)
                .on_toggle(move |_| Message::Toggle(id))
                .style(palette::checkbox::default)
                .into(),
        ],
    )
}

/// Draws the page.
pub fn view<'a>(model: &AppsModel) -> Element<'a, Message> {
    use crate::screens::entity_settings::invite_list::{slate, spinner};
    use flaxative_core::admin::bans::Notice;
    if model.loading {
        return container(spinner())
            .center_x(Fill)
            .padding([64.0, 0.0])
            .into();
    }
    if model.failed {
        return slate(
            IconName::WarningCircle,
            &Notice {
                title: Some(t(FAILED_TO_LOAD)),
                description: t(FAILED_TO_LOAD),
            },
            Some((t(TRY_AGAIN), Message::Retry)),
        );
    }
    if model.apps.is_empty() {
        return slate(
            IconName::AppWindow,
            &Notice {
                title: Some(t(NO_AUTHORIZED_APPLICATIONS)),
                description: t(NONE_AUTHORIZED),
            },
            None,
        );
    }
    let footer = if model.selected > 0 {
        small_button(
            &revoke_n(model.selected),
            Kind::Danger,
            Some(Message::RevokeSelected),
        )
    } else {
        small_button(t(REVOKE_ALL_APPS), Kind::Danger, Some(Message::RevokeAll))
    };
    column![
        Column::with_children(model.apps.iter().map(app_card)).spacing(LIST_GAP),
        container(footer).width(Fill).align_right(Fill),
    ]
    .spacing(DARK.spacing.s6)
    .width(Fill)
    .into()
}

/// The permissions of one application. `Debug` is the name only.
#[derive(Clone, PartialEq, Eq)]
pub struct PermissionsView {
    pub name: String,
    /// Each scope with its description (the scope itself when the original has none).
    pub scopes: Vec<(String, String)>,
}

impl fmt::Debug for PermissionsView {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str("PermissionsView")
    }
}

/// The permissions of the application `state` has open, while it is listed.
#[must_use]
pub fn permissions(app: &App, state: &State) -> Option<PermissionsView> {
    let id = state.permissions?;
    let authorization = app
        .user_settings
        .security
        .authorizations
        .value
        .iter()
        .flatten()
        .find(|authorization| authorization.application.id == id)?;
    Some(PermissionsView {
        name: authorization.application.name.clone(),
        scopes: authorization
            .scopes
            .iter()
            .map(|scope| {
                (
                    scope.clone(),
                    scope_description(scope).map_or_else(|| scope.clone(), str::to_owned),
                )
            })
            .collect(),
    })
}

/// "Permissions for …" (`AuthorizedAppScopesModal`, `AuthorizedAppsTab.tsx:84`): a tag per
/// scope, its name in mono over its description.
pub fn permissions_view<'a>(model: &PermissionsView) -> Element<'a, Message> {
    let spacing = DARK.spacing;
    let tags = Column::with_children(model.scopes.iter().map(|(scope, description)| {
        container(
            column![
                text(scope.clone())
                    .size(SCOPE_SIZE)
                    .line_height(LineHeight::Absolute(Pixels(SCOPE_LINE)))
                    .font(FONT_MONO)
                    .style(palette::text::default),
                text(description.clone())
                    .size(SCOPE_SIZE)
                    .line_height(LineHeight::Absolute(Pixels(SCOPE_LINE)))
                    .style(palette::text::secondary),
            ]
            .spacing(SCOPE_GAP),
        )
        .padding(spacing.s2)
        .width(Fill)
        .style(|theme: &Theme| {
            let colors = theme.colors();
            container::Style {
                background: Some(colors.background_secondary.into()),
                border: border::rounded(SCOPE_RADIUS)
                    .width(1.0)
                    .color(colors.background_modifier_accent),
                ..container::Style::default()
            }
        })
        .into()
    }))
    .spacing(spacing.s2);
    modal::card(
        &tf!(msg!("Permissions for {0}"), 0 = model.name),
        Some(Message::ClosePermissions),
        tags.into(),
        Vec::new(),
        modal::SMALL,
    )
}

/// `base` with the revoke confirm or an application's permissions over it.
pub fn over<'a, M: Clone + 'a>(
    base: Element<'a, M>,
    app: &App,
    state: &State,
    wrap: impl Fn(Message) -> M + Clone + 'a,
) -> Element<'a, M> {
    if let Some(confirm) = app.user_settings.security.revoke.as_ref() {
        let count = confirm.application_ids.len();
        let inner = wrap.clone();
        let card = confirm_card(
            &revoke_n(count),
            revoke_description(count),
            (t(CONTINUE), Kind::Danger),
            confirm.submitting,
            (Message::ConfirmRevoke, Message::CancelRevoke),
        )
        .map(inner);
        return modal::over(base, card, wrap(Message::CancelRevoke));
    }
    if let Some(permissions) = permissions(app, state) {
        let inner = wrap.clone();
        return modal::over(
            base,
            permissions_view(&permissions).map(inner),
            wrap(Message::ClosePermissions),
        );
    }
    base
}
