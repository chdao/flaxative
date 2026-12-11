//! Settings → Accounts (multi-instance spec §6.5, plan Task 22): a fork addition, the original
//! has one account. It is listed in "Your account" after "Account", with one account too.
//!
//! A row per account, in rail order, drawn as the original's account rows of its "Manage
//! accounts" dialog (`fork:fluxer_app/src/features/auth/components/accounts/AccountRow.{tsx,
//! module.css}`, variant `manage`): the 40 px avatar, the username (the account in front in
//! `--accent-success`, "Active account" under it), the instance's host, and the state when the
//! account is not fine ("Expired" for a refused token, as the original says). Where the
//! original has a "More" menu, the row has the spec's buttons: "Switch to" (not on the account
//! in front), "Move up", "Move down" (each only where there is room to move), "Log out" (not
//! on an account signed out already) and "Remove account". Under the rows, "Add an account"
//! (the original dialog's footer button).
//!
//! What the rows show is `flaxative_core::selectors::accounts::accounts_tab`, over the client and
//! its account records ([`model`]). The buttons are about the accounts themselves: they become
//! `ClientAction`s ([`update`]), which the shell puts into the client's queue; "Add an account"
//! takes the rail's way in (the front account's instance prefilled, spec §6.3).
//!
//! "Log out" and "Remove account" differ since Charles's decision of 2026-11-25: "Log out"
//! signs that account out and keeps it, listed with its local data, as "Log out" of Account →
//! "Sign-in details" does for the account in front, and asks nothing first, as that one does
//! not. "Remove account" forgets the account: its record, its folder with its drafts and
//! other local settings, its cache and its keyring entries (spec §10.2). It asks first, with
//! the original's confirm for removing a saved account (`AccountSelector.tsx`, "Remove
//! {displayName}", primary "Remove", danger), whose text says what is deleted ([`over`]).

use flaxative_core::machine::AccountHealth;
use flaxative_core::media_urls::{Avatar, AvatarSource, default_avatar_index};
use flaxative_core::selectors::accounts::{AccountRow, accounts_tab};
use flaxative_core::{AccountKey, App, ClientAction, ClientSnapshot, ClientView};
use flaxative_i18n::{msg, t, tf};
use iced::widget::text::Wrapping;
use iced::widget::{Column, button, column, container, row, svg, text};
use iced::{Center, Color, Fill, Length, Padding, Pixels, border};
use url::Url;

use super::Outcome;
use super::security::{Kind, small_button};
use crate::Element;
use crate::screens::main::media::{self, Animate};
use crate::theme::fonts::{FONT_SANS_MEDIUM, FONT_SANS_SEMIBOLD};
use crate::theme::icons::{self, IconName};
use crate::theme::{DARK, Theme, palette};
use crate::widgets::avatar;

/// The footer's button (`AccountSwitcherModal.tsx`, spec §6.3).
pub const ADD_AN_ACCOUNT: &str = msg!("Add an account");
/// A row's buttons (spec §6.5).
pub const SWITCH_TO: &str = msg!("Switch to");
pub const MOVE_UP: &str = msg!("Move up");
pub const MOVE_DOWN: &str = msg!("Move down");
/// Signs the account out and keeps it: the user settings' "Log out" ([`super::account::LOG_OUT`]).
pub const LOG_OUT: &str = super::account::LOG_OUT;
/// Removes the account and its local data, after [`over`]'s confirm.
pub const REMOVE_ACCOUNT: &str = msg!("Remove account");
/// The confirm's title (`AccountSelector.tsx`: "Remove {displayName}").
pub const REMOVE_TITLE: &str = msg!("Remove {name}");
/// The confirm's text: the original's "This will remove the saved session for this
/// account.", with what this client also deletes.
pub const REMOVE_DESCRIPTION: &str = msg!(
    "This will remove the saved session for this account, and the drafts and other settings this computer keeps for it."
);
/// The confirm's buttons (`AccountSelector.tsx`, `ConfirmModal`).
pub const REMOVE: &str = msg!("Remove");
pub const CANCEL: &str = msg!("Cancel");
/// Under the name of the account in front (`AccountRow.tsx`, `.currentFlag`).
pub const ACTIVE_ACCOUNT: &str = msg!("Active account");
/// A refused token (`AccountRow.tsx` `EXPIRED_DESCRIPTOR`, `.expired`).
pub const EXPIRED: &str = msg!("Expired");
/// The other states, which the original's row does not have.
pub const CONNECTING: &str = msg!("Connecting");
pub const UNREACHABLE: &str = msg!("Can't reach the instance");

/// `MockAvatar size={40}`.
const AVATAR: f32 = 40.0;
/// `.row { border-radius: 0.75rem }`.
const RADIUS: f32 = 12.0;
/// `.manage .mainButton { padding: 0.65rem 0.75rem }`, `.mainButton { gap: 0.75rem }`.
const PADDING: Padding = Padding {
    top: 10.0,
    right: 12.0,
    bottom: 10.0,
    left: 12.0,
};
const GAP: f32 = 12.0;
/// `.manage .primaryLine { font-size: 1rem }`.
const NAME_SIZE: f32 = 16.0;
const NAME_LINE_HEIGHT: f32 = 20.0;
/// `.currentFlag`, `.meta`, `.expired { font-size: 0.75rem }`.
const META_SIZE: f32 = 12.0;
const META_LINE_HEIGHT: f32 = 16.0;
/// `.body { gap: 0.25rem }`.
const BODY_GAP: f32 = 2.0;
/// Between the rows (`.accountList`).
const ROW_GAP: f32 = 8.0;
/// Between a row's buttons.
const BUTTON_GAP: f32 = 8.0;
/// `PlusIcon size={18}` of the footer's button.
const PLUS: f32 = 18.0;

/// What the user did on the tab.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Message {
    /// "Switch to" on an account's row.
    SwitchTo(AccountKey),
    /// "Move up" (`up`) or "Move down".
    Move { key: AccountKey, up: bool },
    /// "Log out" on an account's row.
    LogOut(AccountKey),
    /// "Remove account" on an account's row: opens the confirm ([`over`]).
    Remove(AccountKey),
    /// "Remove" in the confirm.
    ConfirmRemove(AccountKey),
    /// "Cancel" in the confirm, its X, Escape, the backdrop.
    CancelRemove,
    /// "Add an account".
    AddAccount,
}

/// What the tab shows.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct AccountsModel {
    /// One per account, in rail order.
    pub rows: Vec<RowModel>,
}

/// One account's row: what the selector says of it, and its avatar.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct RowModel {
    pub row: AccountRow,
    pub avatar: Avatar,
}

/// The tab for the client `snapshot`: its listed accounts with their records.
#[must_use]
pub fn model(snapshot: &ClientSnapshot) -> AccountsModel {
    let view = snapshot.view();
    let rows = accounts_tab(&view, &snapshot.records);
    AccountsModel {
        rows: rows
            .into_iter()
            .map(|row| {
                let app = view
                    .accounts
                    .iter()
                    .find(|(key, _)| *key == row.key)
                    .map(|(_, app)| *app);
                let known = snapshot.record(row.key).and_then(|record| record.user_id);
                RowModel {
                    avatar: avatar_of(app, known),
                    row,
                }
            })
            .collect(),
    }
}

/// The tab for a store on its own (`flaxative_ui::view(&App, ..)`): its one row.
#[must_use]
pub fn solo(app: &App) -> AccountsModel {
    let rows = accounts_tab(&ClientView::solo(app), &[]);
    AccountsModel {
        rows: rows
            .into_iter()
            .map(|row| RowModel {
                avatar: avatar_of(Some(app), None),
                row,
            })
            .collect(),
    }
}

/// The signed-in user's avatar, else the default one of the user the record names.
fn avatar_of(app: Option<&App>, known: Option<fluxer_proto::Snowflake>) -> Avatar {
    if let Some(app) = app
        && let Some(user) = app.session.user()
    {
        return media::user_avatar(app, user.id, None);
    }
    Avatar::Default(known.map_or(0, default_avatar_index))
}

/// The pictures the tab shows, for the window to load.
#[must_use]
pub fn wanted(model: &AccountsModel) -> Vec<Url> {
    model
        .rows
        .iter()
        .filter_map(|row| match row.avatar.still() {
            AvatarSource::Url(url) => Some(url),
            AvatarSource::Default(_) => None,
        })
        .collect()
}

/// What the shell does about `message`: every button is about the accounts themselves.
/// "Remove account" and the confirm's "Cancel" only open and close the confirm, which is the
/// settings screen's own state ([`apply_local`]).
#[must_use]
pub fn update(message: Message) -> Outcome {
    match message {
        Message::SwitchTo(key) => Outcome::Client(ClientAction::BringToFront(key)),
        Message::Move { key, up } => Outcome::Client(ClientAction::Move { key, up }),
        Message::LogOut(key) => Outcome::Client(ClientAction::LogOut(key)),
        Message::ConfirmRemove(key) => Outcome::Client(ClientAction::Remove(key)),
        Message::Remove(_) | Message::CancelRemove => Outcome::None,
        Message::AddAccount => Outcome::AddAccount,
    }
}

/// Opens or closes the confirm of "Remove account": `removing` is the account it asks about.
pub fn apply_local(removing: &mut Option<AccountKey>, message: &Message) {
    match message {
        Message::Remove(key) => *removing = Some(*key),
        Message::ConfirmRemove(_) | Message::CancelRemove => *removing = None,
        Message::SwitchTo(_) | Message::Move { .. } | Message::LogOut(_) | Message::AddAccount => {}
    }
}

/// The account a removal confirm asks about: its key, and the name the title gives it.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Removing {
    pub key: AccountKey,
    /// The username, else the instance's host.
    pub name: String,
}

impl Removing {
    /// `username` when there is one (not empty), else `host`.
    #[must_use]
    pub fn new(key: AccountKey, username: Option<&str>, host: &str) -> Self {
        let name = username
            .filter(|name| !name.is_empty())
            .unwrap_or(host)
            .to_owned();
        Self { key, name }
    }
}

/// The confirm of "Remove account" for the account `removing`, when the tab `model` lists
/// it (one removed meanwhile asks nothing).
#[must_use]
pub fn confirm_for(model: &AccountsModel, removing: Option<AccountKey>) -> Option<Removing> {
    let key = removing?;
    let row = model.rows.iter().find(|row| row.row.key == key)?;
    Some(Removing::new(key, Some(&row.row.username), &row.row.host))
}

/// `base` with the confirm of a removal over it, while one is asked: the Accounts tab's
/// "Remove account" ([`confirm_for`]) and the login screen's "Remove this account" of a
/// signed-out account (`main::account_state`) share it, since both delete the account's
/// local data. Only "Remove" sends [`Message::ConfirmRemove`]; "Cancel", the X, the
/// backdrop and Escape send [`Message::CancelRemove`]. `map` makes the screen's message of
/// the confirm's.
pub fn over<'a, M: Clone + 'a>(
    base: Element<'a, M>,
    removing: Option<&Removing>,
    map: fn(Message) -> M,
) -> Element<'a, M> {
    let Some(removing) = removing else {
        return base;
    };
    let footer: Vec<Element<'a, Message>> = vec![
        crate::widgets::button::secondary(t(CANCEL))
            .on_press(Message::CancelRemove)
            .into(),
        crate::widgets::button::secondary(t(REMOVE))
            .style(palette::button::danger)
            .on_press(Message::ConfirmRemove(removing.key))
            .into(),
    ];
    let card = crate::widgets::modal::card(
        &tf!(REMOVE_TITLE, name = removing.name),
        Some(Message::CancelRemove),
        crate::widgets::modal::description(t(REMOVE_DESCRIPTION).to_owned()),
        footer,
        crate::widgets::modal::SMALL,
    );
    crate::widgets::modal::over(base, card.map(map), map(Message::CancelRemove))
}

/// Draws the tab; the avatars from `media` when the window gives it.
pub fn view<'a>(model: &AccountsModel, media: Option<&media::State>) -> Element<'a, Message> {
    let mut rows = Column::new().spacing(ROW_GAP).width(Fill);
    for row in &model.rows {
        rows = rows.push(account_row(row, media));
    }
    let add = button(
        row![
            svg(icons::svg(IconName::Plus))
                .width(PLUS)
                .height(PLUS)
                .style(|theme: &Theme, _| svg::Style {
                    color: Some(theme.colors().text_primary),
                }),
            text(t(ADD_AN_ACCOUNT))
                .size(13.0)
                .line_height(Pixels(18.0))
                .font(FONT_SANS_SEMIBOLD),
        ]
        .spacing(8.0)
        .align_y(Center),
    )
    .height(crate::widgets::button::HEIGHT)
    .padding(Padding {
        top: 7.0,
        right: 12.0,
        bottom: 7.0,
        left: 12.0,
    })
    .on_press(Message::AddAccount)
    .style(palette::button::secondary);
    column![rows, add]
        .spacing(DARK.spacing.s4)
        .width(Fill)
        .into()
}

/// One account's card.
fn account_row<'a>(model: &RowModel, media: Option<&media::State>) -> Element<'a, Message> {
    let row_model = &model.row;
    let key = row_model.key;
    let source = media.map_or_else(
        || match model.avatar.still() {
            AvatarSource::Default(index) => avatar::Source::Default(index),
            AvatarSource::Url(_) => avatar::Source::Placeholder,
        },
        |media| media.avatar(&model.avatar, Animate::No),
    );
    let front = row_model.front;
    let name = text(row_model.username.clone())
        .size(NAME_SIZE)
        .line_height(Pixels(NAME_LINE_HEIGHT))
        .font(FONT_SANS_SEMIBOLD)
        .wrapping(Wrapping::None)
        .style(move |theme: &Theme| text::Style {
            color: Some(if front {
                theme.colors().accent_success
            } else {
                theme.colors().text_primary
            }),
        });
    let mut body = Column::new()
        .push(name)
        .push(meta(row_model.host.clone(), |colors| colors.text_tertiary))
        .spacing(BODY_GAP)
        .width(Fill);
    if let Some((label, color)) = state_line(row_model) {
        body = body.push(meta(t(label).to_owned(), color));
    }
    let buttons = row![]
        .push(
            (!front)
                .then(|| small_button(t(SWITCH_TO), Kind::Secondary, Some(Message::SwitchTo(key)))),
        )
        .push(small_button(
            t(MOVE_UP),
            Kind::Secondary,
            row_model
                .can_move_up
                .then_some(Message::Move { key, up: true }),
        ))
        .push(small_button(
            t(MOVE_DOWN),
            Kind::Secondary,
            row_model
                .can_move_down
                .then_some(Message::Move { key, up: false }),
        ))
        .push(
            (row_model.health != AccountHealth::Rejected)
                .then(|| small_button(t(LOG_OUT), Kind::Secondary, Some(Message::LogOut(key)))),
        )
        .push(small_button(
            t(REMOVE_ACCOUNT),
            Kind::Danger,
            Some(Message::Remove(key)),
        ))
        .spacing(BUTTON_GAP)
        .align_y(Center);
    container(
        row![
            avatar::view_on(
                source,
                AVATAR,
                None,
                crate::theme::view_color(|colors| colors.background_secondary),
            ),
            body,
            buttons,
        ]
        .spacing(GAP)
        .align_y(Center),
    )
    .width(Fill)
    .padding(PADDING)
    .style(|theme: &Theme| container::Style {
        background: Some(theme.colors().background_secondary.into()),
        border: border::rounded(RADIUS)
            .width(1.0)
            .color(theme.colors().background_modifier_accent),
        ..container::Style::default()
    })
    .into()
}

/// Picks a colour of the theme.
type Pick = fn(&crate::theme::tokens::Colors) -> Color;

/// The line under the host: "Active account" for the account in front when it is fine, else
/// how the account stands when it is not.
fn state_line(row: &AccountRow) -> Option<(&'static str, Pick)> {
    match row.health {
        AccountHealth::Rejected => Some((EXPIRED, |colors| colors.status_danger)),
        AccountHealth::Unreachable => Some((UNREACHABLE, |colors| colors.status_offline)),
        AccountHealth::Connecting => Some((CONNECTING, |colors| colors.text_tertiary)),
        AccountHealth::Online if row.front => Some((ACTIVE_ACCOUNT, |colors| colors.status_online)),
        AccountHealth::Online => None,
    }
}

/// A 12 px line in `pick`'s colour.
fn meta<'a>(
    content: String,
    pick: fn(&crate::theme::tokens::Colors) -> Color,
) -> Element<'a, Message> {
    text(content)
        .size(META_SIZE)
        .line_height(Pixels(META_LINE_HEIGHT))
        .font(FONT_SANS_MEDIUM)
        .wrapping(Wrapping::None)
        .width(Length::Fill)
        .style(move |theme: &Theme| text::Style {
            color: Some(pick(theme.colors())),
        })
        .into()
}
