//! The community Bans tab (Server administration spec §3.5; `GT/GuildBansTab.tsx`,
//! `GT/UserListItem.tsx`, `MemberListStyles.module.css`, `AM/BannedUserContextMenu.tsx`).
//!
//! ```text
//! Banned users
//! View and manage banned users.
//! [Q Search bans                                   ]
//! +----------------------------------------------------+
//! | (av) spamfarm                                  [⋮] |   right click or ⋮: View details,
//! |      spamfarm#1337                                 |   Revoke ban
//! |----------------------------------------------------|
//! | (av) Hot Head …                                    |
//! +----------------------------------------------------+
//! ```
//!
//! The rows, the search (the original's client-side match over display name, username, tag
//! and reason), the empty slate and the no-match notice are the store's [`BansModel`]; the
//! row menu is [`bans::row_menu`]: "View details" opens the details modal
//! ([`modals::ban_details`](crate::screens::main::modals::ban_details)), "Revoke ban" asks
//! first. While the list loads the page is the spinner alone, as the original's.

use flaxative_core::admin::bans::{self as core_bans, BansModel, ListState, SEARCH_BANS};
use flaxative_core::admin::{AdminAction, BanListAction};
use flaxative_core::menus::{MenuItemKind, MenuRow};
use flaxative_core::{App, Avatar, UserAction, user_avatar};
use flaxative_i18n::{Direction, t};
use fluxer_proto::Snowflake;
use iced::widget::text::{LineHeight, Wrapping};
use iced::widget::{Column, button, column, container, row, space, stack, svg, text};
use iced::{Center, Color, Fill, Padding, Pixels, Point, Rectangle, border};

use super::super::invite_list;
use super::invites::heading;
use crate::Element;
use crate::screens::main::media;
use crate::screens::main::menus::action_at;
use crate::screens::main::message_actions::row_input;
use crate::screens::main::stream_menu::MORE_OPTIONS;
use crate::theme::fonts::FONT_SANS_SEMIBOLD;
use crate::theme::icons::{self, IconName};
use crate::theme::{Theme, palette};
use crate::widgets::context_menu::{self, Item, Menu};
use crate::widgets::text_input::synced;
use crate::widgets::tooltip::tooltip_for;
use crate::widgets::{avatar, popout};

/// `.container { gap: 1rem }`.
const GAP: f32 = 16.0;
/// `.memberGroup { border-radius: 0.75rem }`; `.memberItem { gap: 0.75rem; padding:
/// 0.75rem 1rem }`; `.divider { margin-inline: 1rem; opacity: 0.3 }`.
const GROUP_RADIUS: f32 = 12.0;
const ROW_GAP: f32 = 12.0;
const ROW_PADDING: [f32; 2] = [12.0, 16.0];
const DIVIDER_INSET: f32 = 16.0;
/// `.avatar { 2.5rem }`; `.memberInfo { gap: 0.125rem }`.
const AVATAR: f32 = 40.0;
const INFO_GAP: f32 = 2.0;
/// `.displayName { font-size: 0.9375rem; line-height: 1.3 }`, `.tag { font-size: 0.8125rem }`.
const NAME_SIZE: f32 = 15.0;
const TAG_SIZE: f32 = 13.0;
/// `.moreButton { padding: 0.375rem; border-radius: 0.375rem }`, `.moreButtonIcon { 1.25rem }`.
const MORE_PADDING: f32 = 6.0;
const MORE_ICON: f32 = 20.0;
/// The search field's glass (`MagnifyingGlassIcon size={16} weight="bold"`).
const SEARCH_ICON: f32 = 16.0;
/// `.loadingContainer { gap: 1rem; padding: 3rem 0 }`; `.notice { padding: 1.5rem }`.
const LOADING_PADDING: f32 = 48.0;
const NOTICE_PADDING: f32 = 24.0;
const BODY_SIZE: f32 = 14.0;

/// The page's own state: the open row menu, its user and where it opened.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct State {
    pub menu: Option<(Snowflake, Point)>,
}

/// What the user did on the page.
#[derive(Clone, Debug, PartialEq)]
pub enum Message {
    /// The search field.
    Search(String),
    /// A right click on a row, where the cursor is (window coordinates).
    Open { user_id: Snowflake, position: Point },
    /// The row's "…" button, at its bounds.
    More {
        user_id: Snowflake,
        bounds: Rectangle,
    },
    /// A click outside the open menu.
    CloseMenu,
    /// A row of the open menu, by its index among the drawn rows.
    Pick(usize),
}

/// Applies `message` and says what the store is told.
pub fn update(state: &mut State, message: Message, app: &App) -> Vec<UserAction> {
    match message {
        Message::Search(query) => vec![UserAction::Admin(AdminAction::Bans(
            BanListAction::Search(query),
        ))],
        Message::Open { user_id, position } => {
            state.menu = Some((user_id, position));
            Vec::new()
        }
        Message::More { user_id, bounds } => {
            state.menu = if state.menu.is_some_and(|(open, _)| open == user_id) {
                None
            } else {
                Some((user_id, Point::new(bounds.x, bounds.y + bounds.height)))
            };
            Vec::new()
        }
        Message::CloseMenu => {
            state.menu = None;
            Vec::new()
        }
        Message::Pick(index) => state
            .menu
            .take()
            .and_then(|(user_id, _)| {
                action_at(&core_bans::row_menu(app, user_id), index, None).map(|(_, action)| action)
            })
            .into_iter()
            .collect(),
    }
}

/// Forgets a menu whose user is no longer listed.
pub fn sync(state: &mut State, app: &App) {
    if let Some((user_id, _)) = state.menu
        && core_bans::row_menu(app, user_id).groups.is_empty()
    {
        state.menu = None;
    }
}

/// The avatars the rows show, for the image loader.
#[must_use]
pub fn avatars(app: &App, model: &BansModel) -> Vec<Avatar> {
    let (Some(endpoints), ListState::Rows(rows)) = (app.session.endpoints.as_ref(), &model.state)
    else {
        return Vec::new();
    };
    rows.iter()
        .map(|row| user_avatar(endpoints, &row.user, AVATAR as u16))
        .collect()
}

/// The page.
pub fn view<'a>(
    app: &'a App,
    model: &BansModel,
    state: &State,
    media: &'a media::State,
) -> Element<'a, Message> {
    if model.state == ListState::Loading {
        return container(
            column![
                invite_list::spinner(),
                text(t(core_bans::LOADING_BANNED_USERS))
                    .size(BODY_SIZE)
                    .line_height(LineHeight::Absolute(Pixels(20.0)))
                    .style(muted),
            ]
            .spacing(GAP)
            .align_x(Center),
        )
        .width(Fill)
        .center_x(Fill)
        .padding([LOADING_PADDING, 0.0])
        .into();
    }
    let mut page = column![heading(model.title, model.subtitle), search(&model.search)]
        .spacing(GAP)
        .width(Fill);
    match (&model.state, &model.empty_text) {
        (ListState::Failed(notice), _) => {
            page = page.push(invite_list::slate(IconName::Prohibit, notice, None));
        }
        (_, Some(notice)) if notice.title.is_some() => {
            page = page.push(invite_list::slate(IconName::Prohibit, notice, None));
        }
        (_, Some(notice)) => {
            let description = text(notice.description).size(16).style(muted);
            // Centred by the text's own alignment in a left-to-right language, exactly as
            // before; in a right-to-left one by its container, since `align_x(Center)` on a
            // one-line right-to-left text draws nothing in iced 0.14 (i18n plan Task 9).
            let description: Element<'a, Message> = match flaxative_i18n::direction() {
                Direction::Ltr => description.align_x(Center).width(Fill).into(),
                Direction::Rtl => container(description).center_x(Fill).into(),
            };
            page = page.push(
                container(description)
                    .width(Fill)
                    .padding(NOTICE_PADDING)
                    .style(group_style),
            );
        }
        (ListState::Rows(rows), None) => {
            let open = state.menu.map(|(user_id, _)| user_id);
            let last = rows.len().saturating_sub(1);
            let list = rows
                .iter()
                .enumerate()
                .fold(Column::new(), |list, (index, ban)| {
                    let list = list.push(ban_row(app, ban, open == Some(ban.user.id), media));
                    if index < last {
                        list.push(divider())
                    } else {
                        list
                    }
                });
            page = page.push(container(list).width(Fill).clip(true).style(group_style));
        }
        (ListState::Loading, None) => {}
    }
    page.into()
}

/// `base` with the open row menu over it.
pub fn menu_over<'a, M: Clone + 'a>(
    base: Element<'a, M>,
    app: &App,
    state: &State,
    wrap: impl Fn(Message) -> M + Clone + 'a,
) -> Element<'a, M> {
    let Some((user_id, anchor)) = state.menu else {
        return crate::widgets::covered::alone(base);
    };
    let model = core_bans::row_menu(app, user_id);
    if model.groups.is_empty() {
        return crate::widgets::covered::alone(base);
    }
    let items = model
        .flatten()
        .into_iter()
        .enumerate()
        .map(|(index, row)| match row {
            MenuRow::Separator => Item::Separator,
            MenuRow::Item(item) => Item::Action {
                label: item.label.clone(),
                on_press: wrap(Message::Pick(index)),
                danger: item.danger,
                hint: item.hint.clone(),
                disabled: matches!(item.kind, MenuItemKind::Disabled),
                // `ViewDetailsIcon` (`EyeIcon` bold), `RevokeBanIcon` (`ProhibitIcon` bold).
                icon: Some(if item.danger {
                    IconName::ProhibitBold
                } else {
                    IconName::EyeBold
                }),
            },
        })
        .collect();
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

/// The search field with its glass (`Input leftIcon`).
fn search<'a>(query: &str) -> Element<'a, Message> {
    let field = synced(t(SEARCH_BANS), query)
        .on_input(Message::Search)
        .padding(Padding {
            top: 10.0,
            right: 16.0,
            bottom: 10.0,
            left: 16.0 + SEARCH_ICON + 8.0,
        })
        .style(palette::text_input::default);
    stack![
        field,
        container(
            svg(icons::svg(IconName::MagnifyingGlass))
                .width(SEARCH_ICON)
                .height(SEARCH_ICON)
                .style(|theme: &Theme, _| svg::Style {
                    color: Some(theme.colors().text_secondary),
                }),
        )
        .padding(Padding {
            left: 12.0,
            ..Padding::ZERO
        })
        .height(Fill)
        .center_y(Fill),
    ]
    .into()
}

/// `UserListItem`: the avatar, the name and tag, the "…" button; a right click opens the
/// menu where the cursor is.
fn ban_row<'a>(
    app: &'a App,
    ban: &core_bans::BanRow,
    menu_open: bool,
    media: &'a media::State,
) -> Element<'a, Message> {
    let user_id = ban.user.id;
    let picture: Element<'a, Message> = match app.session.endpoints.as_ref() {
        Some(endpoints) => {
            let avatar = user_avatar(endpoints, &ban.user, AVATAR as u16);
            avatar::view(
                avatar::source(&media.images, &avatar, false, media.elapsed),
                AVATAR,
                None,
            )
        }
        None => avatar::view(avatar::Source::Placeholder, AVATAR, None),
    };
    let info = column![
        text(ban.name.clone())
            .size(NAME_SIZE)
            .line_height(LineHeight::Relative(1.3))
            .font(FONT_SANS_SEMIBOLD)
            .wrapping(Wrapping::None)
            .style(palette::text::default),
        text(ban.tag.clone())
            .size(TAG_SIZE)
            .wrapping(Wrapping::None)
            .style(|theme: &Theme| text::Style {
                color: Some(theme.colors().text_tertiary),
            }),
    ]
    .spacing(INFO_GAP)
    .width(Fill);
    let more = button(
        svg(icons::svg(IconName::DotsThreeVerticalBold))
            .width(MORE_ICON)
            .height(MORE_ICON)
            .style(move |theme: &Theme, status| svg::Style {
                color: Some(if menu_open || status == svg::Status::Hovered {
                    theme.colors().text_primary
                } else {
                    theme.colors().text_tertiary
                }),
            }),
    )
    .padding(MORE_PADDING)
    .style(move |theme: &Theme, status| button::Style {
        background: (menu_open
            || matches!(status, button::Status::Hovered | button::Status::Pressed))
        .then(|| theme.colors().background_modifier_hover.into()),
        border: border::rounded(6),
        ..button::Style::default()
    });
    let more = tooltip_for(
        popout::trigger(more, move |bounds| Message::More { user_id, bounds }),
        t(MORE_OPTIONS),
        iced::widget::tooltip::Position::Top,
    );
    let content = container(
        row![
            row![picture, info]
                .spacing(ROW_GAP)
                .align_y(Center)
                .width(Fill),
            more,
        ]
        .spacing(ROW_GAP)
        .align_y(Center),
    )
    .width(Fill)
    .padding(ROW_PADDING);
    row_input(
        content.into(),
        move |position| Message::Open { user_id, position },
        None,
    )
}

/// `.divider`: a hairline inset from both sides.
fn divider<'a>() -> Element<'a, Message> {
    container(
        container(space().width(Fill).height(1)).style(|theme: &Theme| container::Style {
            background: Some(
                Color {
                    a: 0.3,
                    ..theme.colors().background_header_secondary
                }
                .into(),
            ),
            ..container::Style::default()
        }),
    )
    .padding([0.0, DIVIDER_INSET])
    .into()
}

/// `.memberGroup`, `.notice`: `--background-secondary-alt`, rounded.
fn group_style(theme: &Theme) -> container::Style {
    container::Style {
        background: Some(theme.colors().background_secondary_alt.into()),
        border: border::rounded(GROUP_RADIUS),
        ..container::Style::default()
    }
}

fn muted(theme: &Theme) -> text::Style {
    text::Style {
        color: Some(theme.colors().text_primary_muted),
    }
}
