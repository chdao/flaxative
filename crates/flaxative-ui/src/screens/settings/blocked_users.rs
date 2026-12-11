//! Account → "Blocked users", also the "Blocked users" tab
//! (`fork:fluxer_app/src/features/user/components/modals/tabs/BlockedUsersTab.{tsx,module.css}`,
//! `StatusSlate.module.css`): a card per blocked user, by name, with its 32 px avatar
//! (no presence), name and tag, "Unblock" and a more button (View profile, Copy username,
//! Copy user ID); "No blocked users" when there are none.
//!
//! "Unblock" asks first and Shift skips the asking, as the original
//! (`BlockedUsersTab.tsx:53-60` passes `bypassConfirm` and the Shift tip):
//! `FriendSurface::BlockedList` is `ConfirmRule::ConfirmShiftSkips`.

use std::time::Duration;

use flaxative_core::social::{BlockedUserRow, BlockedUsersModel, FriendButton, blocked_users};
use flaxative_core::{App, ProfileTab, UserAction};
use flaxative_i18n::{msg, t};
use fluxer_proto::Snowflake;
use iced::widget::text::Wrapping;
use iced::widget::{Column, button, column, container, row, svg, text};
use iced::{Center, Color, Fill, Pixels, Point, Rectangle, border};

use super::{Outcome, section};
use crate::Element;
use crate::images::Images;
use crate::theme::fonts::FONT_SANS_SEMIBOLD;
use crate::theme::icons::{self, IconName};
use crate::theme::{DARK, Theme, palette};
use crate::widgets::context_menu::{self, Item, Menu};
use crate::widgets::{avatar, popout};

/// `VIEW_PROFILE_DESCRIPTOR`, `COPY_USERNAME_DESCRIPTOR`, `COPY_USER_ID_DESCRIPTOR`.
pub const VIEW_PROFILE: &str = msg!("View profile");
pub const COPY_USERNAME: &str = msg!("Copy username");
pub const COPY_USER_ID: &str = msg!("Copy user ID");

/// `StatusAwareAvatar size={32}`.
const AVATAR: f32 = 32.0;
/// `.userCard { min-height: 3.25rem; border-radius: 0.5rem }`.
const CARD_MIN_HEIGHT: f32 = 52.0;
const CARD_RADIUS: f32 = 8.0;
/// `.moreIcon { width: 1rem }`; the small square button is 2 rem.
const MORE_ICON: f32 = 16.0;
const SMALL_BUTTON: f32 = 32.0;
/// `.icon { width: 2.75rem }` of the status slate; `.title { font-size: 1.125rem;
/// line-height: 1.5rem }`; `.container { min-height: 7.5rem }`.
const SLATE_ICON: f32 = 44.0;
const SLATE_TITLE: f32 = 18.0;
const SLATE_MIN_HEIGHT: f32 = 120.0;

/// The section's own state: its open more menu.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct State {
    pub menu: Option<(Snowflake, Point)>,
}

/// What the user did in the section.
#[derive(Clone, Debug, PartialEq)]
pub enum Message {
    Unblock(FriendButton),
    More {
        user_id: Snowflake,
        bounds: Rectangle,
    },
    CloseMenu,
    ViewProfile(Snowflake),
    CopyUsername(Snowflake),
    CopyUserId(Snowflake),
}

/// The section's model.
#[must_use]
pub fn model(app: &App) -> BlockedUsersModel {
    blocked_users(app)
}

/// Applies `message`; `shift`: Shift is held (it skips the Unblock confirm).
pub fn update(state: &mut State, message: Message, app: &App, shift: bool) -> Outcome {
    let row = |user: Snowflake| {
        blocked_users(app)
            .rows
            .into_iter()
            .find(|row| row.user == user)
    };
    match message {
        Message::Unblock(button) => {
            state.menu = None;
            button.action(shift).map_or(Outcome::None, Outcome::Action)
        }
        Message::More { user_id, bounds } => {
            state.menu = if state.menu.is_some_and(|(open, _)| open == user_id) {
                None
            } else {
                Some((user_id, Point::new(bounds.x, bounds.y + bounds.height)))
            };
            Outcome::None
        }
        Message::CloseMenu => {
            state.menu = None;
            Outcome::None
        }
        Message::ViewProfile(user_id) => {
            state.menu = None;
            Outcome::Action(UserAction::OpenProfileModal {
                user_id,
                guild_id: None,
                tab: ProfileTab::Overview,
            })
        }
        Message::CopyUsername(user_id) => {
            state.menu = None;
            row(user_id).map_or(Outcome::None, |row| Outcome::Copy(row.tag))
        }
        Message::CopyUserId(user_id) => {
            state.menu = None;
            Outcome::Copy(user_id.to_string())
        }
    }
}

/// The section.
pub fn view<'a>(model: &BlockedUsersModel, images: Option<&Images>) -> Element<'a, Message> {
    let content: Element<'a, Message> = match &model.empty {
        Some(empty) => container(
            column![
                svg(icons::svg(IconName::Prohibit))
                    .width(SLATE_ICON)
                    .height(SLATE_ICON)
                    .style(|theme: &Theme, _| svg::Style {
                        color: Some(theme.colors().text_primary_muted),
                    }),
                text(empty.title.clone())
                    .size(SLATE_TITLE)
                    .line_height(Pixels(24.0))
                    .font(FONT_SANS_SEMIBOLD),
                text(empty.body.clone()).style(|theme: &Theme| text::Style {
                    color: Some(theme.colors().text_primary_muted),
                }),
            ]
            .spacing(DARK.spacing.s3)
            .align_x(Center),
        )
        .width(Fill)
        .center_x(Fill)
        .center_y(SLATE_MIN_HEIGHT)
        .into(),
        None => model
            .rows
            .iter()
            .fold(Column::new().spacing(DARK.spacing.s2), |list, each| {
                list.push(card(each, images))
            })
            .into(),
    };
    section(model.title, None, Some(content))
}

/// One blocked user's card.
fn card<'a>(model: &BlockedUserRow, images: Option<&Images>) -> Element<'a, Message> {
    let user = model.user;
    let source = images.map_or(avatar::Source::Placeholder, |images| {
        avatar::source(images, &model.avatar, false, Duration::ZERO)
    });
    let picture = button(avatar::view_on(
        source,
        AVATAR,
        None,
        crate::theme::view_color(|colors| colors.background_secondary_alt),
    ))
    .padding(0)
    .on_press(Message::ViewProfile(user))
    .style(|_: &Theme, _| button::Style::default());
    let name = button(
        row![
            text(model.name.clone())
                .size(14)
                .line_height(Pixels(20.0))
                .font(FONT_SANS_SEMIBOLD)
                .wrapping(Wrapping::None),
            text(model.tag.clone())
                .size(12)
                .line_height(Pixels(16.0))
                .wrapping(Wrapping::None)
                .style(|theme: &Theme| text::Style {
                    color: Some(Color {
                        a: 0.5,
                        ..theme.colors().text_primary
                    }),
                }),
        ]
        .spacing(DARK.spacing.s1)
        .align_y(Center),
    )
    .padding(0)
    .on_press(Message::ViewProfile(user))
    .style(|theme: &Theme, _| button::Style {
        text_color: theme.colors().text_primary,
        ..button::Style::default()
    });
    let unblock = crate::widgets::button::secondary(&model.unblock.label)
        .height(SMALL_BUTTON)
        .padding([6, 12])
        .width(iced::Length::Shrink)
        .on_press(Message::Unblock(model.unblock.clone()));
    let more = button(
        container(
            svg(icons::svg(IconName::DotsThreeVerticalBold))
                .width(MORE_ICON)
                .height(MORE_ICON)
                .style(palette::svg::icon),
        )
        .center(SMALL_BUTTON),
    )
    .padding(0)
    .width(SMALL_BUTTON)
    .height(SMALL_BUTTON)
    .style(palette::button::secondary);
    let more = popout::trigger(more, move |bounds| Message::More {
        user_id: user,
        bounds,
    });
    container(
        row![
            row![picture, name]
                .spacing(DARK.spacing.s2)
                .align_y(Center)
                .width(Fill),
            row![unblock, more].spacing(DARK.spacing.s1).align_y(Center),
        ]
        .spacing(DARK.spacing.s3)
        .align_y(Center),
    )
    .width(Fill)
    .center_y(CARD_MIN_HEIGHT)
    .padding([DARK.spacing.s2, DARK.spacing.s3])
    .style(|theme: &Theme| {
        let colors = theme.colors();
        container::Style {
            background: Some(colors.background_secondary_alt.into()),
            border: border::rounded(CARD_RADIUS)
                .width(1)
                .color(colors.background_modifier_accent),
            ..container::Style::default()
        }
    })
    .into()
}

/// `base` with the open more menu over it.
pub fn menu_over<'a, M: Clone + 'a>(
    base: Element<'a, M>,
    state: &State,
    wrap: impl Fn(Message) -> M + Clone + 'a,
) -> Element<'a, M> {
    let Some((user, anchor)) = state.menu else {
        return base;
    };
    let action = |label: &'static str, message: Message| Item::Action {
        label: t(label).to_owned(),
        on_press: wrap(message),
        danger: false,
        hint: None,
        disabled: false,
        icon: None,
    };
    let items = vec![
        action(VIEW_PROFILE, Message::ViewProfile(user)),
        Item::Separator,
        action(COPY_USERNAME, Message::CopyUsername(user)),
        action(COPY_USER_ID, Message::CopyUserId(user)),
    ];
    context_menu::view(
        base,
        Menu {
            items,
            anchor,
            open_submenu: None,
            on_submenu: Box::new({
                let wrap = wrap.clone();
                move |_| wrap(Message::CloseMenu)
            }),
            on_close: wrap(Message::CloseMenu),
        },
    )
}
