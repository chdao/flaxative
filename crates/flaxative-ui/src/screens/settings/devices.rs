//! Settings → Devices (Settings spec §8.4, row 36): `fork:fluxer_app/src/features/user/
//! components/modals/tabs/DevicesTab.{tsx,module.css}` and `auth/components/modals/
//! DeviceRevokeModal.tsx`, drawn from `flaxative_core::selectors::settings_pages::devices_page`.
//!
//! "Current device", then "Other devices": a card per session with its device icon, what it
//! runs ("Android • Fluxer"), where and when it was last used, "View details" and, on the
//! other devices only, "Revoke device" and a tick box. The original's Shift+X selection mode
//! is the tick boxes (spec §15 D9): with some ticked, "Sign out N devices"; with none and two
//! other devices or more, "Sign out all other devices". Every sign-out asks first; the store
//! sends it through the identity check and lists the devices again after it.
//!
//! A session's hash, address, location and client description are personal: they are in the
//! page only while it shows them, every type holding one debugs as its name, and the goldens
//! show the fixtures' made-up values only.

use std::fmt;

use flaxative_core::settings::Private;
use flaxative_core::settings::security::SecurityAction;
use flaxative_core::{App, UserAction};
use flaxative_i18n::{msg, t, tf};
use fluxer_proto::models::{AuthSession, SessionDevice};
use iced::widget::text::LineHeight;
use iced::widget::{Column, Row, button, checkbox, column, container, row, svg, text};
use iced::{Center, Fill, Length, Pixels, border};

use super::security::{CONTINUE, Kind, State, TRY_AGAIN, confirm_card, small_button};
use super::{Outcome, section};
use crate::Element;
use crate::theme::fonts::{FONT_MONO, FONT_SANS_SEMIBOLD};
use crate::theme::icons::{self, IconName};
use crate::theme::{DARK, Theme, palette};
use crate::widgets::modal;

/// `DevicesTab.tsx:399`.
pub const CURRENT_DEVICE: &str = msg!("Current device");
/// `DevicesTab.tsx:409`.
pub const OTHER_DEVICES: &str = msg!("Other devices");
/// `UNKNOWN_DEVICE_DESCRIPTOR` (`user/utils/UserMessageDescriptors.ts:196`).
pub const UNKNOWN_DEVICE: &str = msg!("Unknown device");
/// `UNKNOWN_DESCRIPTOR` (`i18n/utils/CommonMessageDescriptors.ts:784`).
pub const UNKNOWN: &str = msg!("Unknown");
/// `VIEW_DEVICE_DETAILS_DESCRIPTOR` (`DevicesTab.tsx:48`).
pub const VIEW_DETAILS: &str = msg!("View details");
/// `REVOKE_DEVICE_DESCRIPTOR` (`user/utils/UserMessageDescriptors.ts:191`).
pub const REVOKE_DEVICE: &str = msg!("Revoke device");
/// `DeviceRevokeModal.tsx:16` and `DevicesTab.tsx:469`.
pub const SIGN_OUT_ALL_OTHER_DEVICES: &str = msg!("Sign out all other devices");
/// `NETWORK_ERROR_DESCRIPTOR` (`DevicesTab.tsx:52`).
pub const NETWORK_ERROR: &str = msg!("Network error");
/// `WE_RE_HAVING_TROUBLE_CONNECTING_TO_THE_SPACE_DESCRIPTOR` (`DevicesTab.tsx:56`).
pub const TROUBLE_CONNECTING: &str = msg!(
    "We're having trouble connecting to the space-time continuum. Check your connection and try again."
);
/// The details modal (`DevicesTab.tsx:118-161`).
pub const DEVICE_DETAILS: &str = msg!("Device details");
pub const DEVICE: &str = msg!("Device");
pub const CLIENT: &str = msg!("Client");
pub const LOCATION: &str = msg!("Location");
pub const IP_ADDRESS: &str = msg!("IP address");
pub const LAST_USED: &str = msg!("Last used");
pub const CURRENT_SESSION: &str = msg!("Current session");

/// `SIGN_OUT_SELECTED_DEVICES_DESCRIPTOR` (`DevicesTab.tsx:61`) and the revoke modal's
/// title (`DeviceRevokeModal.tsx:36-41`): "Sign out 1 device", "Sign out 3 devices".
#[must_use]
pub fn sign_out_n(count: usize) -> String {
    tf!(
        msg!("{count, plural, one {Sign out # device} other {Sign out # devices}}"),
        count = count
    )
}

/// The revoke modal's text (`DeviceRevokeModal.tsx:64-67`).
#[must_use]
pub fn sign_out_description(count: usize) -> String {
    tf!(
        msg!(
            "This will sign out the selected {sessionCount, plural, one {device} other {devices}} from your account. You will need to sign in again on each device."
        ),
        sessionCount = count
    )
}

/// `.authSession { padding: 0.625rem 0.75rem; border-radius: 0.5rem; gap: 0.75rem }`.
const CARD_PADDING: [f32; 2] = [10.0, 12.0];
const CARD_RADIUS: f32 = 8.0;
const CARD_GAP: f32 = 12.0;
/// `.authSessionContent { gap: 0.625rem }`, `.iconContainer { 2.25rem }`, `.icon { 1.25rem }`.
const CONTENT_GAP: f32 = 10.0;
const ICON_CIRCLE: f32 = 36.0;
const ICON: f32 = 20.0;
/// `.authSessionTitle { font-size: 0.8125rem; line-height: 1.125rem }`,
/// `.authSessionLocation { font-size: 0.71875rem; line-height: 1rem }`, `gap: 0.25rem`.
const TITLE_SIZE: f32 = 13.0;
const TITLE_LINE: f32 = 18.0;
const META_SIZE: f32 = 11.5;
const META_LINE: f32 = 16.0;
const INFO_GAP: f32 = 4.0;
/// `.statusDot { 0.25rem; margin: 0 0.25rem }`.
const DOT: f32 = 4.0;
const DOT_MARGIN: f32 = 4.0;
/// `.infoButton, .revokeButton { 1.75rem; border-radius: 0.25rem }`, `.actionIcon
/// { 0.875rem }`; `.authSessionActions { gap: 0.75rem }`.
const ACTION_BUTTON: f32 = 28.0;
const ACTION_ICON: f32 = 14.0;
const ACTIONS_GAP: f32 = 8.0;
/// `.devicesGrid { gap: 0.5rem }`.
const LIST_GAP: f32 = 8.0;
/// `.deviceDetailRow { grid-template-columns: minmax(6rem, 0.4fr) 1fr; gap: 0.75rem }`,
/// `.deviceDetailList { gap: 0.625rem }`.
const DETAIL_LABEL_WIDTH: f32 = 120.0;
const DETAIL_GAP: f32 = 12.0;
const DETAIL_LIST_GAP: f32 = 10.0;

/// What the user did on the page or its modals. Hashes debug as `Private(..)`.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Message {
    /// "Try again".
    Retry,
    /// A tick box of another device.
    Toggle(Private<String>),
    /// "Revoke device" on another device.
    Revoke(Private<String>),
    /// "View details".
    Details(Private<String>),
    /// The details modal's X, Escape, the backdrop.
    CloseDetails,
    /// "Sign out N devices".
    SignOutSelected,
    /// "Sign out all other devices".
    SignOutAll,
    /// "Continue" in the sign-out confirm.
    ConfirmSignOut,
    /// "Cancel" in it.
    CancelSignOut,
}

fn security(action: SecurityAction) -> Outcome {
    Outcome::Action(UserAction::Settings(
        flaxative_core::settings::SettingsAction::Security(action),
    ))
}

/// Turns a message into what the shell has to do.
pub fn update(state: &mut State, message: Message, _app: &App) -> Outcome {
    match message {
        Message::Retry => security(SecurityAction::RefreshSessions),
        Message::Toggle(hash) => security(SecurityAction::ToggleSession(hash)),
        Message::Revoke(hash) => security(SecurityAction::SignOutSession(hash)),
        Message::Details(hash) => {
            state.details = Some(hash);
            Outcome::None
        }
        Message::CloseDetails => {
            state.details = None;
            Outcome::None
        }
        Message::SignOutSelected => security(SecurityAction::SignOutSelected),
        Message::SignOutAll => security(SecurityAction::SignOutAllOthers),
        Message::ConfirmSignOut => security(SecurityAction::ConfirmSignOut),
        Message::CancelSignOut => security(SecurityAction::CancelSignOut),
    }
}

/// One session as the page shows it. `Debug` is the name only.
#[derive(Clone, PartialEq, Eq)]
pub struct DeviceRow {
    pub hash: Private<String>,
    /// What it runs: the client alone, or the system and the client.
    pub title: Vec<String>,
    /// Where, and when it was last used (not for the current device), with " · ".
    pub meta: Option<String>,
    pub mobile: bool,
    /// This device: no "Revoke device", no tick box.
    pub current: bool,
    pub selected: bool,
}

impl fmt::Debug for DeviceRow {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str("DeviceRow")
    }
}

/// What the page shows.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct DevicesModel {
    pub current: Option<DeviceRow>,
    pub others: Vec<DeviceRow>,
    /// "Sign out N devices", N ticked.
    pub selected: usize,
    /// "Sign out all other devices".
    pub sign_out_all: bool,
    /// The spinner: the list is on its way and nothing is listed yet.
    pub loading: bool,
}

/// `getLocationLabel` (`auth/models/AuthSession.ts:41-47`): city, region and country that
/// are there, with ", ".
fn location(session: &AuthSession) -> Option<String> {
    let location = session.client_info.as_ref()?.location.as_ref()?;
    let parts: Vec<&str> = [&location.city, &location.region, &location.country]
        .into_iter()
        .flatten()
        .map(String::as_str)
        .filter(|part| !part.is_empty())
        .collect();
    (!parts.is_empty()).then(|| parts.join(", "))
}

/// `formatAuthSessionLastUsed`: how long ago, or "Unknown".
fn last_used(app: &App, session: &AuthSession) -> String {
    session.approx_last_used_at.map_or_else(
        || t(UNKNOWN).to_owned(),
        |at| flaxative_core::admin::members::recent_or_relative(at, app.notif_settings.now()),
    )
}

/// `clientOs ?? "Unknown device"`, `clientPlatform ?? "Unknown"`.
fn os_and_platform(session: &AuthSession) -> (String, String) {
    let info = session.client_info.as_ref();
    (
        info.and_then(|info| info.os.clone())
            .unwrap_or_else(|| t(UNKNOWN_DEVICE).to_owned()),
        info.and_then(|info| info.platform.clone())
            .unwrap_or_else(|| t(UNKNOWN).to_owned()),
    )
}

fn row_of(app: &App, session: &AuthSession) -> DeviceRow {
    let (os, platform) = os_and_platform(session);
    let browser = session
        .client_info
        .as_ref()
        .and_then(|info| info.browser.as_ref());
    let meta = [
        location(session),
        (!session.current).then(|| last_used(app, session)),
    ]
    .into_iter()
    .flatten()
    .collect::<Vec<_>>();
    DeviceRow {
        hash: Private(session.id_hash.clone()),
        // `authSession.clientBrowser === null ? platformLabel : clientOs • platformLabel`.
        title: if browser.is_some() {
            vec![os, platform]
        } else {
            vec![platform]
        },
        meta: (!meta.is_empty()).then(|| meta.join(" · ")),
        mobile: session
            .client_info
            .as_ref()
            .is_some_and(|info| info.device == SessionDevice::Mobile),
        current: session.current,
        selected: app
            .user_settings
            .security
            .selected_sessions
            .iter()
            .any(|hash| hash.0 == session.id_hash),
    }
}

/// The page's model.
#[must_use]
pub fn model(app: &App) -> DevicesModel {
    let page = flaxative_core::selectors::settings_pages::devices_page(app);
    DevicesModel {
        current: page.current.as_ref().map(|session| row_of(app, session)),
        others: page
            .others
            .iter()
            .map(|session| row_of(app, session))
            .collect(),
        selected: page.selected,
        sign_out_all: page.sign_out_all,
        loading: page.loading && page.current.is_none(),
    }
}

/// A 36 px circle in `--background-tertiary` with `icon` in `--text-tertiary`.
pub(crate) fn round_icon<'a, M: 'a>(icon: IconName) -> Element<'a, M> {
    container(
        svg(icons::svg(icon))
            .width(ICON)
            .height(ICON)
            .style(|theme: &Theme, _| svg::Style {
                color: Some(theme.colors().text_tertiary),
            }),
    )
    .center(ICON_CIRCLE)
    .style(|theme: &Theme| container::Style {
        background: Some(theme.colors().background_tertiary.into()),
        border: border::rounded(ICON_CIRCLE / 2.0),
        ..container::Style::default()
    })
    .into()
}

/// `.infoButton` / `.revokeButton`: a 28 px square, the icon in `--text-tertiary`, the
/// hover's background behind it.
pub(crate) fn icon_button<'a, M: Clone + 'a>(icon: IconName, on_press: M) -> Element<'a, M> {
    button(
        container(
            svg(icons::svg(icon))
                .width(ACTION_ICON)
                .height(ACTION_ICON)
                .style(|theme: &Theme, status| svg::Style {
                    color: Some(match status {
                        svg::Status::Hovered => theme.colors().text_primary,
                        svg::Status::Idle => theme.colors().text_tertiary,
                    }),
                }),
        )
        .center(Fill),
    )
    .width(ACTION_BUTTON)
    .height(ACTION_BUTTON)
    .padding(0)
    .style(|theme: &Theme, status| button::Style {
        border: border::rounded(4.0),
        ..palette::button::ghost(theme, status)
    })
    .on_press(on_press)
    .into()
}

/// `.authSession` / `.appCard`: the leading icon, the two lines, then the actions.
pub(crate) fn list_card<'a, M: 'a>(
    leading: Element<'a, M>,
    title: Element<'a, M>,
    meta: Option<String>,
    actions: Vec<Element<'a, M>>,
) -> Element<'a, M> {
    let info = Column::new()
        .push(title)
        .push(meta.map(|meta| {
            text(meta)
                .size(META_SIZE)
                .line_height(LineHeight::Absolute(Pixels(META_LINE)))
                .wrapping(iced::widget::text::Wrapping::None)
                .style(|theme: &Theme| text::Style {
                    color: Some(theme.colors().text_primary_muted),
                })
        }))
        .spacing(INFO_GAP)
        .width(Fill)
        .clip(true);
    container(
        row![
            row![leading, info]
                .spacing(CONTENT_GAP)
                .align_y(Center)
                .width(Fill),
            Row::with_children(actions)
                .spacing(ACTIONS_GAP)
                .align_y(Center),
        ]
        .spacing(CARD_GAP)
        .align_y(Center),
    )
    .padding(CARD_PADDING)
    .width(Fill)
    .style(|theme: &Theme| {
        let colors = theme.colors();
        container::Style {
            background: Some(colors.background_secondary.into()),
            border: border::rounded(CARD_RADIUS)
                .width(1.0)
                .color(colors.background_header_secondary),
            text_color: Some(colors.text_primary),
            ..container::Style::default()
        }
    })
    .into()
}

/// `.authSessionTitle`, 13 px semibold.
pub(crate) fn card_title<'a, M: 'a>(content: String) -> Element<'a, M> {
    text(content)
        .size(TITLE_SIZE)
        .line_height(LineHeight::Absolute(Pixels(TITLE_LINE)))
        .font(FONT_SANS_SEMIBOLD)
        .wrapping(iced::widget::text::Wrapping::None)
        .style(palette::text::default)
        .into()
}

/// The device's title: its parts with the 4 px dot between them (`StatusDot`).
fn device_title<'a>(parts: &[String]) -> Element<'a, Message> {
    let mut line = Row::new().align_y(Center).spacing(DOT_MARGIN);
    for (index, part) in parts.iter().enumerate() {
        if index > 0 {
            line = line.push(
                container(iced::widget::space())
                    .width(DOT)
                    .height(DOT)
                    .style(|theme: &Theme| container::Style {
                        background: Some(theme.colors().text_primary_muted.into()),
                        border: border::rounded(DOT / 2.0),
                        ..container::Style::default()
                    }),
            );
        }
        line = line.push(card_title(part.clone()));
    }
    line.into()
}

fn device_card<'a>(device: &DeviceRow) -> Element<'a, Message> {
    let mut actions = vec![icon_button(
        IconName::Info,
        Message::Details(device.hash.clone()),
    )];
    if !device.current {
        actions.push(icon_button(
            IconName::X,
            Message::Revoke(device.hash.clone()),
        ));
        let hash = device.hash.clone();
        actions.push(
            checkbox(device.selected)
                .on_toggle(move |_| Message::Toggle(hash.clone()))
                .style(palette::checkbox::default)
                .into(),
        );
    }
    list_card(
        round_icon(if device.mobile {
            IconName::DeviceMobile
        } else {
            IconName::Monitor
        }),
        device_title(&device.title),
        device.meta.clone(),
        actions,
    )
}

/// Draws the page.
pub fn view<'a>(model: &DevicesModel) -> Element<'a, Message> {
    let spacing = DARK.spacing;
    let Some(current) = &model.current else {
        if model.loading {
            return container(crate::screens::entity_settings::invite_list::spinner())
                .center_x(Fill)
                .padding([64.0, 0.0])
                .into();
        }
        return crate::screens::entity_settings::invite_list::slate(
            IconName::WarningCircle,
            &flaxative_core::admin::bans::Notice {
                title: Some(t(NETWORK_ERROR)),
                description: t(TROUBLE_CONNECTING),
            },
            Some((t(TRY_AGAIN), Message::Retry)),
        );
    };
    let mut page = Column::new().spacing(spacing.s6).width(Fill).push(section(
        t(CURRENT_DEVICE),
        None,
        Some(device_card(current)),
    ));
    if !model.others.is_empty() {
        let list = Column::with_children(model.others.iter().map(device_card)).spacing(LIST_GAP);
        page = page.push(section(t(OTHER_DEVICES), None, Some(list.into())));
    }
    let footer = if model.selected > 0 {
        Some(small_button(
            &sign_out_n(model.selected),
            Kind::Danger,
            Some(Message::SignOutSelected),
        ))
    } else if model.sign_out_all {
        Some(small_button(
            t(SIGN_OUT_ALL_OTHER_DEVICES),
            Kind::Danger,
            Some(Message::SignOutAll),
        ))
    } else {
        None
    };
    page = page.push(footer.map(|button| container(button).width(Fill).align_right(Fill)));
    page.into()
}

/// The details of one device. `Debug` is the name only.
#[derive(Clone, PartialEq, Eq)]
pub struct DetailsView {
    pub rows: Vec<(&'static str, String)>,
}

impl fmt::Debug for DetailsView {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str("DetailsView")
    }
}

/// "Device details" of the device `state` has open, while it is listed.
#[must_use]
pub fn details(app: &App, state: &State) -> Option<DetailsView> {
    let hash = state.details.as_ref()?;
    let session = app
        .user_settings
        .security
        .sessions
        .value
        .iter()
        .flatten()
        .find(|session| session.id_hash == hash.0)?;
    let (os, platform) = os_and_platform(session);
    let mut rows = vec![(DEVICE, os), (CLIENT, platform)];
    rows.extend(location(session).map(|place| (LOCATION, place)));
    rows.extend(session.masked_ip.clone().map(|ip| (IP_ADDRESS, ip)));
    rows.push((
        LAST_USED,
        if session.current {
            t(CURRENT_SESSION).to_owned()
        } else {
            last_used(app, session)
        },
    ));
    Some(DetailsView { rows })
}

/// The details modal's card.
pub fn details_view<'a>(model: &DetailsView) -> Element<'a, Message> {
    let list = Column::with_children(model.rows.iter().map(|(label, value)| {
        let value = text(value.clone())
            .size(TITLE_SIZE)
            .line_height(LineHeight::Absolute(Pixels(TITLE_LINE)))
            .style(palette::text::default);
        let value = if *label == IP_ADDRESS {
            value.font(FONT_MONO)
        } else {
            value
        };
        row![
            text(t(label))
                .size(12.0)
                .line_height(LineHeight::Absolute(Pixels(16.0)))
                .width(DETAIL_LABEL_WIDTH)
                .style(|theme: &Theme| text::Style {
                    color: Some(theme.colors().text_primary_muted),
                }),
            container(value).width(Fill),
        ]
        .spacing(DETAIL_GAP)
        .align_y(iced::alignment::Vertical::Bottom)
        .into()
    }))
    .spacing(DETAIL_LIST_GAP);
    modal::card(
        t(DEVICE_DETAILS),
        Some(Message::CloseDetails),
        column![list].width(Length::Fill).into(),
        Vec::new(),
        modal::SMALL,
    )
}

/// `base` with the sign-out confirm or a device's details over it.
pub fn over<'a, M: Clone + 'a>(
    base: Element<'a, M>,
    app: &App,
    state: &State,
    wrap: impl Fn(Message) -> M + Clone + 'a,
) -> Element<'a, M> {
    if let Some(confirm) = app.user_settings.security.sign_out.as_ref() {
        let count = confirm.hashes.0.len();
        let inner = wrap.clone();
        let card = confirm_card(
            &sign_out_n(count),
            sign_out_description(count),
            (t(CONTINUE), Kind::Primary),
            confirm.submitting,
            (Message::ConfirmSignOut, Message::CancelSignOut),
        )
        .map(inner);
        return modal::over(base, card, wrap(Message::CancelSignOut));
    }
    if let Some(details) = details(app, state) {
        let inner = wrap.clone();
        return modal::over(
            base,
            details_view(&details).map(inner),
            wrap(Message::CloseDetails),
        );
    }
    base
}
