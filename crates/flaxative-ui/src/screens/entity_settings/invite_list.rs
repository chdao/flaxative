//! The list of invites shared by the community Invites tab (Server administration 24,
//! `GT/GuildInvitesTab.tsx`) and a channel's (Server administration 30,
//! `CT/ChannelInvitesTab.tsx`): the spinner, the date toggle, the column headings and one
//! row per invite (`feat/invite/components/{InviteDateToggle,InviteListItem}.tsx` and their
//! CSS modules), or the empty and failure slates (`StatusSlate`).
//!
//! ```text
//! [ ] Show creation date instead of expiration date
//!  INVITER        CHANNEL       CODE            USES      EXPIRES
//! +--------------------------------------------------------------------+ (x)
//! | (av) Ada L.   # general     forked   [copy]  17        Never        |
//! |               Lobby                                                |
//! +--------------------------------------------------------------------+
//! ```
//!
//! Everything comes from the store's [`InviteListModel`]: the rows, the date column (the
//! countdown follows the store's clock), the slates. As in the original, the copy button and
//! the round revoke button at the row's corner show while the pointer is over the row.
//! "Copy invite link" and "Revoke invite" go to the store ([`InviteListAction`]), which
//! copies the link and asks before revoking.

use flaxative_core::admin::AdminAction;
use flaxative_core::admin::InviteListAction;
use flaxative_core::admin::bans::{ListState, Notice};
use flaxative_core::admin::invites::{
    CHANNEL, CODE, COPY_INVITE_LINK, CREATED, DateColumn, EXPIRES, INVITER, InviteListModel,
    InviteRow, InviteScope, REVOKE_INVITE, SHOW_CREATED_DATE, TRY_AGAIN, USES,
};
use flaxative_core::{App, Avatar, UserAction, user_avatar};
use flaxative_i18n::{Direction, msg, t};
use iced::widget::text::{LineHeight, Wrapping};
use iced::widget::{
    Column, Row, button, checkbox, column, container, hover, row, space, stack, svg, text,
};
use iced::{Center, Color, Fill, Font, Length, Padding, Pixels, Shadow, Vector, border};

use crate::Element;
use crate::screens::main::media;
use crate::theme::fonts::{FONT_MONO, FONT_SANS_MEDIUM, FONT_SANS_SEMIBOLD};
use crate::theme::icons::{self, IconName};
use crate::theme::{Theme, palette};
use crate::widgets::tooltip::tooltip_for;
use crate::widgets::{avatar, button as buttons};

/// `.itemWithChannel { grid-template-columns: 10.625rem 8.125rem minmax(8.75rem, 1fr)
/// 5.625rem 8.75rem; gap: 0.5rem }`.
const WITH_CHANNEL: [f32; 4] = [170.0, 130.0, 90.0, 140.0];
const WITH_CHANNEL_GAP: f32 = 8.0;
/// `.itemWithoutChannel { grid-template-columns: 11.875rem minmax(8.75rem, 1fr) 5.625rem
/// 8.75rem; gap: 0.75rem }`.
const WITHOUT_CHANNEL: [f32; 3] = [190.0, 90.0, 140.0];
const WITHOUT_CHANNEL_GAP: f32 = 12.0;
/// `.item { padding: 0.75rem; border-radius: 0.375rem }`; `.header { padding: 0 0.75rem
/// 0.5rem }`.
const ITEM_PADDING: f32 = 12.0;
const ITEM_RADIUS: f32 = 6.0;
const HEADER_BOTTOM: f32 = 8.0;
/// `.invitesContainer { gap: 0.75rem }`. (`.inviteItems { gap: 0.5rem }` is the room
/// [`REVOKE_OUTSET`] leaves above each row.)
const CONTAINER_GAP: f32 = 12.0;
/// `.revokeButton { top: -0.5rem; inset-inline-end: -0.5rem; padding: 0.5rem }`, its 12 px
/// `XIcon`: the room the corner button takes outside the row.
const REVOKE_OUTSET: f32 = 8.0;
const REVOKE_PADDING: f32 = 8.0;
const REVOKE_ICON: f32 = 12.0;
const REVOKE_SIZE: f32 = REVOKE_ICON + 2.0 * REVOKE_PADDING + 2.0;
/// `.copyButton { padding: 0.25rem; border-radius: 0.25rem }`, `.copyIcon { 1rem }`.
const COPY_PADDING: f32 = 4.0;
const COPY_ICON: f32 = 16.0;
const COPY_SIZE: f32 = COPY_ICON + 2.0 * COPY_PADDING;
/// `.avatar { 2rem }`; `.row { gap: 0.5rem }`; `.channelIcon` 20 px.
const AVATAR: f32 = 32.0;
const CELL_GAP: f32 = 8.0;
const CHANNEL_ICON: f32 = 20.0;
/// `.headerColumn`, `.label`: 0.75rem semibold, upper case.
const HEADING_SIZE: f32 = 12.0;
/// `.username`, `.inviteCode`, `.usesText`, `.dateText`: 0.875rem; `.categoryName`: 0.75rem.
const BODY_SIZE: f32 = 14.0;
const SMALL_SIZE: f32 = 12.0;
/// `InviteDateToggle`: `Checkbox size="small"`, `.label { font-size: 0.875rem;
/// line-height: 1.25rem }`.
const CHECKBOX: f32 = 16.0;
/// `Spinner` (medium): three 0.5 rem dots, 0.125 rem apart, `--text-secondary` at 30 %;
/// `.spinnerContainer { padding: 2rem 0 }`.
const SPINNER_DOT: f32 = 8.0;
const SPINNER_GAP: f32 = 2.0;
const SPINNER_PADDING: f32 = 32.0;
/// `StatusSlate`: `.icon { 2.75rem }`, `.title { 1.125rem / 1.5rem }`, `gap: var(--spacing-3)`,
/// `.fullHeight { min-height: 20rem }`, `.description { max-width: 32rem }`.
const SLATE_ICON: f32 = 44.0;
const SLATE_TITLE: f32 = 18.0;
const SLATE_TITLE_LINE: f32 = 24.0;
const SLATE_GAP: f32 = 12.0;
const SLATE_MIN_HEIGHT: f32 = 320.0;
const SLATE_TEXT_WIDTH: f32 = 512.0;

/// `INVITE_MASKED_WHILE_SHARING_DESCRIPTOR` (`invite/components/InviteListItem.tsx:49-52`):
/// a code's place while streaming privacy masks invite links (Settings plan Task 22).
pub const INVITE_HIDDEN: &str = msg!("Invite hidden while sharing");
/// `COPY_PAUSED_WHILE_SHARING_DESCRIPTOR` (`InviteListItem.tsx:53-56`): the disabled copy
/// button's tooltip meanwhile.
pub const COPY_PAUSED: &str = msg!("Copy paused while sharing");

/// What the user did in the list.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Message {
    /// "Copy invite link" of a row.
    Copy(String),
    /// "Revoke invite" of a row (the store asks first).
    Revoke(String),
    /// "Show creation date instead of expiration date".
    ShowCreatedDate(bool),
    /// "Try again" after the list failed to load.
    Retry,
}

/// What the store is told.
#[must_use]
pub fn update(message: Message) -> Vec<UserAction> {
    let action = match message {
        Message::Copy(code) => InviteListAction::Copy { code },
        Message::Revoke(code) => InviteListAction::Revoke {
            code,
            confirmed: false,
        },
        Message::ShowCreatedDate(on) => InviteListAction::ShowCreatedDate(on),
        Message::Retry => InviteListAction::Retry,
    };
    vec![UserAction::Admin(AdminAction::Invites(action))]
}

/// The avatars the rows show, for the image loader.
#[must_use]
pub fn avatars(app: &App, model: &InviteListModel) -> Vec<Avatar> {
    let (Some(endpoints), ListState::Rows(rows)) = (app.session.endpoints.as_ref(), &model.state)
    else {
        return Vec::new();
    };
    rows.iter()
        .filter_map(|row| row.inviter.as_ref())
        .map(|user| user_avatar(endpoints, user, AVATAR as u16))
        .collect()
}

/// The list part of an Invites tab, under its heading: the spinner, the toggle with the
/// rows, or the slate.
pub fn view<'a>(
    app: &'a App,
    model: &InviteListModel,
    media: &'a media::State,
) -> Element<'a, Message> {
    let show_channel = model.scope == InviteScope::Guild;
    match &model.state {
        ListState::Loading => container(spinner())
            .width(Fill)
            .center_x(Fill)
            .padding([SPINNER_PADDING, 0.0])
            .into(),
        ListState::Failed(notice) => slate(
            IconName::WarningCircle,
            notice,
            Some((t(TRY_AGAIN), Message::Retry)),
        ),
        ListState::Rows(rows) => {
            if let Some(notice) = &model.empty_text {
                return slate(IconName::UserPlus, notice, None);
            }
            let created = model.date_column == DateColumn::Created;
            let items = rows.iter().fold(Column::new(), |items, row| {
                items.push(item(app, row, show_channel, media))
            });
            column![
                date_toggle(created),
                column![header(show_channel, created), items],
            ]
            .spacing(CONTAINER_GAP)
            .width(Fill)
            .into()
        }
    }
}

/// `InviteDateToggle`.
fn date_toggle<'a>(created: bool) -> Element<'a, Message> {
    row![
        checkbox(created)
            .on_toggle(Message::ShowCreatedDate)
            .size(CHECKBOX)
            .style(palette::checkbox::default),
        button(
            text(t(SHOW_CREATED_DATE))
                .size(BODY_SIZE)
                .line_height(LineHeight::Absolute(Pixels(20.0)))
        )
        .padding(0)
        .on_press(Message::ShowCreatedDate(!created))
        .style(|theme: &Theme, _| button::Style {
            text_color: theme.colors().text_primary,
            ..button::Style::default()
        }),
    ]
    .spacing(8)
    .align_y(Center)
    .into()
}

/// `InviteListHeader`: the column headings over the rows.
fn header<'a>(show_channel: bool, created: bool) -> Element<'a, Message> {
    let heading = |label: &str| -> Element<'a, Message> {
        text(label.to_uppercase())
            .size(HEADING_SIZE)
            .font(FONT_SANS_SEMIBOLD)
            .wrapping(Wrapping::None)
            .style(|theme: &Theme| text::Style {
                color: Some(theme.colors().text_primary_muted),
            })
            .into()
    };
    let date = t(if created { CREATED } else { EXPIRES });
    let cells: Vec<Element<'a, Message>> = if show_channel {
        vec![
            heading(t(INVITER)),
            heading(t(CHANNEL)),
            heading(t(CODE)),
            heading(t(USES)),
            heading(date),
        ]
    } else {
        vec![
            heading(t(INVITER)),
            heading(t(CODE)),
            heading(t(USES)),
            heading(date),
        ]
    };
    container(grid(cells, show_channel))
        .padding(Padding {
            top: 0.0,
            right: ITEM_PADDING + REVOKE_OUTSET,
            bottom: HEADER_BOTTOM,
            left: ITEM_PADDING,
        })
        .width(Fill)
        .into()
}

/// The grid of a row or of the headings: the columns' widths, the code column filling the
/// rest.
fn grid<'a>(cells: Vec<Element<'a, Message>>, show_channel: bool) -> Element<'a, Message> {
    let widths: Vec<Length> = if show_channel {
        vec![
            WITH_CHANNEL[0].into(),
            WITH_CHANNEL[1].into(),
            Fill,
            WITH_CHANNEL[2].into(),
            WITH_CHANNEL[3].into(),
        ]
    } else {
        vec![
            WITHOUT_CHANNEL[0].into(),
            Fill,
            WITHOUT_CHANNEL[1].into(),
            WITHOUT_CHANNEL[2].into(),
        ]
    };
    let gap = if show_channel {
        WITH_CHANNEL_GAP
    } else {
        WITHOUT_CHANNEL_GAP
    };
    cells
        .into_iter()
        .zip(widths)
        .fold(Row::new(), |grid, (cell, width)| {
            grid.push(container(cell).width(width).clip(true))
        })
        .spacing(gap)
        .align_y(Center)
        .width(Fill)
        .into()
}

/// One invite: the row, and over it while the pointer is there the same row with only its
/// copy button and the revoke button at its corner drawn.
fn item<'a>(
    app: &'a App,
    row: &InviteRow,
    show_channel: bool,
    media: &'a media::State,
) -> Element<'a, Message> {
    hover(
        layer(app, row, show_channel, media, false),
        layer(app, row, show_channel, media, true),
    )
}

/// The row with room above and after it for the revoke button (`.revokeButton` sits
/// half outside the row). `buttons`: the hover layer, where only the buttons are drawn and
/// everything else keeps its place, invisible.
fn layer<'a>(
    app: &'a App,
    row: &InviteRow,
    show_channel: bool,
    media: &'a media::State,
    buttons: bool,
) -> Element<'a, Message> {
    let visible = !buttons;
    let ink = move |color: Color| {
        if visible { color } else { Color::TRANSPARENT }
    };
    let body = |content: String, font: Font, size: f32| -> Element<'a, Message> {
        text(content)
            .size(size)
            .font(font)
            .wrapping(Wrapping::None)
            .style(move |theme: &Theme| text::Style {
                color: Some(ink(theme.colors().text_primary)),
            })
            .into()
    };
    let muted = |content: String, size: f32| -> Element<'a, Message> {
        text(content)
            .size(size)
            .wrapping(Wrapping::None)
            .style(move |theme: &Theme| text::Style {
                color: Some(ink(theme.colors().text_primary_muted)),
            })
            .into()
    };

    // Inviter: the avatar and the name, or "Unknown".
    let inviter: Element<'a, Message> = match (&row.inviter, app.session.endpoints.as_ref()) {
        (Some(user), Some(endpoints)) => {
            let picture: Element<'a, Message> = if visible {
                let avatar = user_avatar(endpoints, user, AVATAR as u16);
                avatar::view(
                    avatar::source(&media.images, &avatar, false, media.elapsed),
                    AVATAR,
                    None,
                )
            } else {
                space().width(AVATAR).height(AVATAR).into()
            };
            row![
                picture,
                body(row.inviter_name.clone(), FONT_SANS_MEDIUM, BODY_SIZE)
            ]
            .spacing(CELL_GAP)
            .align_y(Center)
            .into()
        }
        _ => muted(row.inviter_name.clone(), BODY_SIZE),
    };

    // Channel: its icon, its name and its category.
    let channel: Element<'a, Message> = match row.channel.as_ref().and_then(|cell| {
        app.channels
            .by_id
            .get(&cell.id)
            .map(|channel| (cell, channel))
    }) {
        Some((cell, channel)) => {
            let icon =
                icons::for_channel(flaxative_core::selectors::sidebar::row_icon(app, channel));
            let mut info = column![
                text(cell.name.clone())
                    .size(BODY_SIZE)
                    .font(FONT_SANS_MEDIUM)
                    .wrapping(Wrapping::None)
                    .style(move |theme: &Theme| text::Style {
                        color: Some(ink(theme.colors().text_primary)),
                    })
            ];
            if let Some(category) = &cell.category {
                info = info.push(
                    text(category.clone())
                        .size(SMALL_SIZE)
                        .wrapping(Wrapping::None)
                        .style(move |theme: &Theme| text::Style {
                            color: Some(ink(theme.colors().text_tertiary)),
                        }),
                );
            }
            row![
                svg(icons::svg(icon))
                    .width(CHANNEL_ICON)
                    .height(CHANNEL_ICON)
                    .style(move |theme: &Theme, _| svg::Style {
                        color: Some(ink(theme.colors().text_tertiary)),
                    }),
                info.width(Fill),
            ]
            .spacing(CELL_GAP)
            .align_y(Center)
            .into()
        }
        None => space().into(),
    };

    // Code: the code and, on the hover layer, "Copy invite link"; while streaming privacy
    // masks invite links, "Invite hidden while sharing" and the copy button disabled
    // (`InviteListItem.tsx:145,212-224`).
    let masked = flaxative_core::settings::streamer::masks(app).invite_links;
    let copy: Element<'a, Message> = if buttons {
        tooltip_for(
            button(
                svg(icons::svg(IconName::ClipboardFill))
                    .width(COPY_ICON)
                    .height(COPY_ICON)
                    .style(|theme: &Theme, status| svg::Style {
                        color: Some(match status {
                            svg::Status::Hovered => theme.colors().text_primary,
                            svg::Status::Idle => theme.colors().text_primary_muted,
                        }),
                    }),
            )
            .padding(COPY_PADDING)
            .on_press_maybe((!masked).then(|| Message::Copy(row.code.clone())))
            .style(|theme: &Theme, status| button::Style {
                background: matches!(status, button::Status::Hovered | button::Status::Pressed)
                    .then(|| theme.colors().background_header_secondary.into()),
                border: border::rounded(4),
                ..button::Style::default()
            }),
            t(if masked {
                COPY_PAUSED
            } else {
                COPY_INVITE_LINK
            }),
            iced::widget::tooltip::Position::Top,
        )
        .into()
    } else {
        space().width(COPY_SIZE).height(COPY_SIZE).into()
    };
    let code = row![
        container(if masked {
            body(t(INVITE_HIDDEN).to_owned(), FONT_MONO, BODY_SIZE)
        } else {
            body(row.code.clone(), FONT_MONO, BODY_SIZE)
        })
        .clip(true),
        copy
    ]
    .spacing(CELL_GAP)
    .align_y(Center);

    let uses = body(row.uses_text.clone(), FONT_MONO, BODY_SIZE);
    let date = body(
        row.date_text.clone(),
        if row.date_monospace {
            FONT_MONO
        } else {
            crate::theme::fonts::FONT_SANS
        },
        BODY_SIZE,
    );

    let cells: Vec<Element<'a, Message>> = if show_channel {
        vec![inviter, channel, code.into(), uses, date]
    } else {
        vec![inviter, code.into(), uses, date]
    };
    let card = container(grid(cells, show_channel))
        .padding(ITEM_PADDING)
        .width(Fill)
        .style(move |theme: &Theme| {
            let colors = theme.colors();
            container::Style {
                background: visible.then(|| colors.background_secondary.into()),
                border: border::rounded(ITEM_RADIUS)
                    .width(1)
                    .color(ink(colors.background_header_secondary)),
                ..container::Style::default()
            }
        });
    let card = container(card).padding(Padding {
        top: REVOKE_OUTSET,
        right: REVOKE_OUTSET,
        bottom: 0.0,
        left: 0.0,
    });
    if !buttons {
        // `.inviteItems { gap: 0.5rem }`: the room above each row is the gap.
        return container(card).width(Fill).into();
    }
    let revoke = tooltip_for(
        button(
            svg(icons::svg(IconName::X))
                .width(REVOKE_ICON)
                .height(REVOKE_ICON)
                .style(|theme: &Theme, status| svg::Style {
                    color: Some(match status {
                        svg::Status::Hovered => Color::WHITE,
                        svg::Status::Idle => theme.colors().text_primary_muted,
                    }),
                }),
        )
        .padding(REVOKE_PADDING)
        .width(REVOKE_SIZE)
        .height(REVOKE_SIZE)
        .on_press(Message::Revoke(row.code.clone()))
        .style(|theme: &Theme, status| {
            let colors = theme.colors();
            let hovered = matches!(status, button::Status::Hovered | button::Status::Pressed);
            button::Style {
                background: Some(
                    if hovered {
                        colors.status_danger
                    } else {
                        colors.background_primary
                    }
                    .into(),
                ),
                border: border::rounded(REVOKE_SIZE / 2.0)
                    .width(1)
                    .color(if hovered {
                        colors.status_danger
                    } else {
                        colors.background_header_secondary
                    }),
                shadow: Shadow {
                    color: palette::shadow(0.1),
                    offset: Vector::new(0.0, 4.0),
                    blur_radius: 6.0,
                },
                ..button::Style::default()
            }
        }),
        t(REVOKE_INVITE),
        iced::widget::tooltip::Position::Top,
    );
    stack![card, container(revoke).width(Fill).align_right(Fill),]
        .width(Fill)
        .into()
}

/// `Spinner`: three dots, drawn still.
pub(crate) fn spinner<'a, M: 'a>() -> Element<'a, M> {
    let dot = || {
        container(space())
            .width(SPINNER_DOT)
            .height(SPINNER_DOT)
            .style(|theme: &Theme| container::Style {
                background: Some(
                    Color {
                        a: 0.3,
                        ..theme.colors().text_secondary
                    }
                    .into(),
                ),
                border: border::rounded(4),
                ..container::Style::default()
            })
    };
    row![dot(), dot(), dot()].spacing(SPINNER_GAP).into()
}

/// `StatusSlate` (`fullHeight`): the icon, the title, the text and, with `action`, its
/// primary button ("Try again", or the channel tab's "Create invite").
pub(crate) fn slate<'a, M: Clone + 'a>(
    icon: IconName,
    notice: &Notice,
    action: Option<(&str, M)>,
) -> Element<'a, M> {
    let mut content = Column::new().spacing(SLATE_GAP).align_x(Center).push(
        svg(icons::svg(icon))
            .width(SLATE_ICON)
            .height(SLATE_ICON)
            .style(|theme: &Theme, _| svg::Style {
                color: Some(theme.colors().text_primary_muted),
            }),
    );
    if let Some(title) = notice.title {
        content = content.push(
            text(title)
                .size(SLATE_TITLE)
                .line_height(LineHeight::Absolute(Pixels(SLATE_TITLE_LINE)))
                .font(FONT_SANS_SEMIBOLD)
                .style(palette::text::default),
        );
    }
    let description = text(notice.description)
        .size(BODY_SIZE)
        .style(|theme: &Theme| text::Style {
            color: Some(theme.colors().text_primary_muted),
        });
    // Centred by the text's own alignment in a left-to-right language, exactly as before; in
    // a right-to-left one by the slate's column, which centres the text's own box, since
    // `align_x(Center)` on a one-line right-to-left text draws nothing in iced 0.14 (i18n
    // plan Task 9).
    let description: Element<'a, M> = match flaxative_i18n::direction() {
        Direction::Ltr => description.align_x(Center).into(),
        Direction::Rtl => description.into(),
    };
    content = content.push(container(description).max_width(SLATE_TEXT_WIDTH));
    if let Some((label, action)) = action {
        content = content.push(
            container(
                buttons::primary(label)
                    .width(Length::Shrink)
                    .on_press(action),
            )
            .padding(Padding {
                top: 8.0,
                ..Padding::ZERO
            }),
        );
    }
    container(content)
        .width(Fill)
        .center_x(Fill)
        .center_y(SLATE_MIN_HEIGHT)
        .padding([8.0, 0.0])
        .into()
}
