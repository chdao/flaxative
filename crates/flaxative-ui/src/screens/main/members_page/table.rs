//! The table (`MembersTableView.tsx`, `MembersTableHeaderRow.tsx`, `MemberTableRow.tsx`,
//! `MembersTableBody.tsx`, `MembersTableEmptyState.tsx`, `MembersTableProgressSlot.tsx`,
//! `MembersTableFooter.tsx`, `feat/ui/components/Pagination.{tsx,module.css}`; the metrics
//! of `GuildMembersPage.module.css` and `app/globals.css` `--guild-members-*`).
//!
//! The columns are `--guild-members-columns`: `minmax(15rem, 2.2fr) minmax(7.5rem, 1fr)
//! minmax(7.5rem, 1fr) minmax(9.375rem, 1.15fr) minmax(10rem, 1.35fr) 4.5rem`, sized as CSS
//! grid sizes them ([`column_widths`]). Narrower than their minimums (`--guild-members-min-width`),
//! the table keeps them and scrolls sideways under the footer (`.tableViewport
//! { overflow-x: auto }`). The progress bar slides across its track, 1.4 s a pass
//! (`MembersTableProgressSlot`, #777 items 1 and 3).

use flaxative_core::App;
use flaxative_core::admin::members::{
    COMMUNITY_OWNER, MemberRow, MembersColumn, MembersPageModel, MembersPageState, PageButton,
    ROWS_PER_PAGE, VIEW_ALL_ROLES,
};
use flaxative_core::time::{Style, TimeSettings};
use flaxative_i18n::t;
use fluxer_proto::{Snowflake, Timestamp};
use iced::widget::text::{LineHeight, Wrapping};
use iced::widget::tooltip::Position;
use iced::widget::{
    Column, Row, button, column, container, responsive, row, scrollable, space, svg, text,
};
use iced::{Center, Fill, Length, Padding, Pixels};
use time::{OffsetDateTime, UtcOffset};

use super::{AVATAR, Message, row_avatar, swatch};
use crate::Element;
use crate::screens::main::media;
use crate::screens::main::menus::role_color;
use crate::screens::main::message_actions::row_input;
use crate::theme::fonts::{FONT_SANS_BOLD, FONT_SANS_MEDIUM, FONT_SANS_SEMIBOLD};
use crate::theme::icons::{self, IconName};
use crate::theme::palette::mix;
use crate::theme::{Theme, palette};
use crate::widgets::stateful::Stateful;
use crate::widgets::tooltip::tooltip_for;
use crate::widgets::{avatar, popout};

/// The five data columns' minimums and flex factors (`--guild-members-columns`).
const MIN_WIDTHS: [f32; 5] = [240.0, 120.0, 120.0, 150.0, 160.0];
const FLEX: [f32; 5] = [2.2, 1.0, 1.0, 1.15, 1.35];
/// `4.5rem`: the "…" column.
const ACTIONS_WIDTH: f32 = 72.0;
/// `.tableWrapper { border: 0.0625rem; border-radius: 0.5rem }`.
const RADIUS: f32 = 8.0;
/// `.headerCell { padding: 0.3125rem 0.875rem; font-size: 0.6875rem; font-weight: 700 }`.
const HEADER_PADDING: Padding = Padding {
    top: 5.0,
    right: 14.0,
    bottom: 5.0,
    left: 14.0,
};
const HEADER_SIZE: f32 = 11.0;
const HEADER_LINE: f32 = 16.0;
/// `.thContent { gap: 0.25rem }`; `.filterButton { padding: 0.125rem; border-radius:
/// 0.25rem }` around the 12 px funnel.
const HEADER_GAP: f32 = 4.0;
const FUNNEL: f32 = 12.0;
const FUNNEL_PADDING: f32 = 2.0;
/// `.progressSlotVisible { height: 0.125rem }`.
const PROGRESS_HEIGHT: f32 = 2.0;
/// `--guild-members-table-row-min-height: 3rem`; `.cell { padding: 0 0.875rem; font-size:
/// 0.875rem }`.
const ROW_HEIGHT: f32 = 48.0;
const CELL_PADDING: f32 = 14.0;
/// `.actionsColumn { padding-inline: 0.5rem }`.
const ACTIONS_PADDING: f32 = 8.0;
/// `.nameCell { gap: 0.625rem }`, `.nameInfo { gap: 0.0625rem }`, `.nameRow { gap: 0.25rem }`.
const NAME_GAP: f32 = 10.0;
const INFO_GAP: f32 = 1.0;
const NAME_ROW_GAP: f32 = 4.0;
/// `.displayName { font-size: 0.875rem; font-weight: 600; line-height: 1.3 }`.
const NAME_SIZE: f32 = 14.0;
/// `.ownerIcon { 0.875rem }`.
const CROWN: f32 = 14.0;
/// `.tag { font-size: 0.75rem; line-height: 1.25 }`.
const TAG_SIZE: f32 = 12.0;
/// `.timestampText { font-size: 0.8125rem }`.
const DATE_SIZE: f32 = 13.0;
/// `.pill`, `.rolePill`, `.overflowPill`: `font-size: 0.75rem`, `padding: 0.125rem 0.5rem`
/// (the "+n" `0.125rem 0.375rem`); the role pill `border-radius: 0.25rem`, `gap: 0.375rem`.
const PILL_SIZE: f32 = 12.0;
const PILL_LINE: f32 = 16.0;
const PILL_PADDING: [f32; 2] = [2.0, 8.0];
const OVERFLOW_PADDING: [f32; 2] = [2.0, 6.0];
const ROLE_RADIUS: f32 = 4.0;
const ROLE_GAP: f32 = 6.0;
/// `.roleDot { 0.5625rem }`; `.rolesCell { gap: 0.25rem }`.
const ROLE_DOT: f32 = 9.0;
const ROLES_GAP: f32 = 4.0;
/// `.actionsButton { 1.75rem; border-radius: 50% }` with an 18 px `DotsThreeVerticalIcon`.
const ACTIONS_BUTTON: f32 = 28.0;
const ACTIONS_ICON: f32 = 18.0;
/// `.emptyState { padding: 2rem }`.
const EMPTY_PADDING: f32 = 32.0;
const BODY_SIZE: f32 = 14.0;
/// `.footer { padding: 0.75rem 0.875rem; font-size: 0.8125rem; gap: 0.75rem }`,
/// `.footerLeft { gap: 0.5rem }`, `.pageSizeSelect { width: 5.5rem }`.
const FOOTER_PADDING: [f32; 2] = [12.0, 14.0];
const FOOTER_SIZE: f32 = 13.0;
const FOOTER_GAP: f32 = 8.0;
const SELECT_WIDTH: f32 = 88.0;
const SELECT_HEIGHT: f32 = 32.0;
const SELECT_CARET: f32 = 14.0;
/// `.pageButton { 2rem; border-radius: 50%; font-size: 0.875rem; font-weight: 500 }`,
/// `.paginationWrapper { gap: 0.25rem }`.
const PAGE_BUTTON: f32 = 32.0;
const PAGE_SIZE_TEXT: f32 = 14.0;
const PAGE_GAP: f32 = 4.0;

/// The table: its frame, the column headers, the progress slot, the rows (or the empty
/// state) and the footer.
pub(super) fn view<'a>(
    app: &'a App,
    model: &MembersPageModel,
    media: &'a media::State,
    active: Option<Snowflake>,
    utc_offset: UtcOffset,
    jump: Option<super::Jump>,
) -> Element<'a, Message> {
    let model = model.clone();
    let table = responsive(move |size| {
        // Inside the 1 px border.
        let width = size.width - 2.0;
        let widths = column_widths(width);
        let surface = table(app, &model, media, active, utc_offset, &widths);
        let surface_width: f32 = widths.iter().sum::<f32>() + ACTIONS_WIDTH;
        let viewport: Element<'a, Message> = if surface_width > width + 0.5 {
            scrollable(container(surface).width(surface_width).height(Fill))
                .width(Fill)
                .height(Fill)
                .direction(scrollable::Direction::Horizontal(
                    scrollable::Scrollbar::new().width(4).scroller_width(4),
                ))
                .into()
        } else {
            surface
        };
        column![viewport]
            .push(model.footer.then(|| footer(&model, jump)))
            .width(Fill)
            .height(Fill)
            .into()
    });
    container(table)
        .width(Fill)
        .height(Fill)
        .clip(true)
        .style(|theme: &Theme| container::Style {
            background: Some(theme.colors().background_secondary_alt.into()),
            border: iced::border::rounded(RADIUS)
                .width(1.0)
                .color(theme.colors().background_header_secondary),
            ..container::Style::default()
        })
        .into()
}

/// The data columns' widths in a table `width` wide (CSS grid's `minmax(min, fr)` tracks
/// beside the fixed actions column): the room is shared by flex factor, a column whose
/// share is under its minimum gets its minimum and the rest is shared again. Without room
/// for every minimum, each column has its minimum and the table scrolls sideways.
#[must_use]
pub fn column_widths(width: f32) -> [f32; 5] {
    let room = (width - ACTIONS_WIDTH).max(0.0);
    let total_min: f32 = MIN_WIDTHS.iter().sum();
    if room <= total_min {
        return MIN_WIDTHS;
    }
    let mut frozen = [false; 5];
    loop {
        let fixed: f32 = (0..5).filter(|i| frozen[*i]).map(|i| MIN_WIDTHS[i]).sum();
        let flex: f32 = (0..5).filter(|i| !frozen[*i]).map(|i| FLEX[i]).sum();
        let unit = (room - fixed) / flex;
        let mut changed = false;
        for i in 0..5 {
            if !frozen[i] && FLEX[i] * unit < MIN_WIDTHS[i] {
                frozen[i] = true;
                changed = true;
            }
        }
        if !changed {
            return std::array::from_fn(|i| {
                if frozen[i] {
                    MIN_WIDTHS[i]
                } else {
                    FLEX[i] * unit
                }
            });
        }
    }
}

fn table<'a>(
    app: &'a App,
    model: &MembersPageModel,
    media: &'a media::State,
    active: Option<Snowflake>,
    utc_offset: UtcOffset,
    widths: &[f32; 5],
) -> Element<'a, Message> {
    let body: Element<'a, Message> = match &model.state {
        MembersPageState::Rows => {
            let rows =
                model
                    .rows
                    .iter()
                    .enumerate()
                    .fold(Column::new(), |rows, (index, member)| {
                        rows.push(member_row(
                            app,
                            model.guild_id,
                            member,
                            media,
                            active == Some(member.user),
                            index + 1 == model.rows.len(),
                            utc_offset,
                            widths,
                        ))
                    });
            scrollable(rows)
                .height(Fill)
                .width(Fill)
                .direction(scrollable::Direction::Vertical(
                    scrollable::Scrollbar::new().width(4).scroller_width(4),
                ))
                .into()
        }
        MembersPageState::Failed(notice) | MembersPageState::Empty(notice) => {
            empty_state(notice.clone())
        }
        MembersPageState::Loading | MembersPageState::Indexing => {
            space().width(Fill).height(Fill).into()
        }
    };
    column![
        header_row(&model.columns, widths),
        progress_slot(super::progress(model)),
        body,
    ]
    .width(Fill)
    .height(Fill)
    .into()
}

/// The five data cells and the actions cell of a row, in the columns' widths.
fn cells<'a>(
    data: [Element<'a, Message>; 5],
    actions: Element<'a, Message>,
    padding: Padding,
    widths: &[f32; 5],
) -> Row<'a, Message, Theme> {
    let mut cells = Row::new().width(Fill).align_y(Center);
    for (cell, width) in data.into_iter().zip(widths) {
        cells = cells.push(container(cell).width(*width).padding(padding).clip(true));
    }
    cells.push(
        container(actions)
            .width(ACTIONS_WIDTH)
            .center_x(ACTIONS_WIDTH)
            .padding([0.0, ACTIONS_PADDING]),
    )
}

/// A hairline under the header and between rows (`--background-header-secondary`).
fn rule<'a>() -> Element<'a, Message> {
    container(space().width(Fill).height(1))
        .style(|theme: &Theme| container::Style {
            background: Some(theme.colors().background_header_secondary.into()),
            ..container::Style::default()
        })
        .into()
}

/// `MembersTableHeaderRow`: the uppercase labels, a funnel after those that filter.
fn header_row<'a>(columns: &[MembersColumn], widths: &[f32; 5]) -> Element<'a, Message> {
    let mut labels = columns
        .iter()
        .zip(widths)
        .map(|(column, width)| header_cell(column, *width));
    let data = std::array::from_fn(|_| labels.next().unwrap_or_else(|| space().width(Fill).into()));
    column![cells(data, space().into(), HEADER_PADDING, widths), rule()].into()
}

/// A column's label, cut where its funnel would no longer fit in the `width` of its column
/// (`.thContent { min-width: 0; flex-wrap: nowrap }`), and its funnel.
fn header_cell<'a>(column: &MembersColumn, width: f32) -> Element<'a, Message> {
    let label = text(column.label.to_uppercase())
        .size(HEADER_SIZE)
        .line_height(Pixels(HEADER_LINE))
        .font(FONT_SANS_BOLD)
        .wrapping(Wrapping::None)
        .style(|theme: &Theme| text::Style {
            color: Some(theme.colors().text_tertiary),
        });
    let funnel = column.filter.map(|filter| {
        let active = filter.active;
        let icon = svg(icons::svg(if active {
            IconName::FunnelFill
        } else {
            IconName::FunnelBold
        }))
        .width(FUNNEL)
        .height(FUNNEL)
        .style(move |theme: &Theme, status| svg::Style {
            // `.filterButtonActive { color: var(--focus-primary) }`: `--focus-primary` is
            // not a generated token; `--text-link` is the theme's blue.
            color: Some(if active {
                theme.colors().text_link
            } else if status == svg::Status::Hovered {
                theme.colors().text_primary
            } else {
                theme.colors().text_tertiary
            }),
        });
        let kind = filter.kind;
        tooltip_for(
            popout::trigger(container(icon).padding(FUNNEL_PADDING), move |bounds| {
                Message::OpenFilter {
                    filter: kind,
                    bounds,
                }
            }),
            filter.label,
            Position::Top,
        )
    });
    let room = width - HEADER_PADDING.left - HEADER_PADDING.right;
    let room = if funnel.is_some() {
        room - HEADER_GAP - FUNNEL - 2.0 * FUNNEL_PADDING
    } else {
        room
    };
    row![container(label).max_width(room.max(0.0)).clip(true)]
        .push(funnel)
        .spacing(HEADER_GAP)
        .align_y(Center)
        .into()
}

/// `MembersTableProgressSlot`: a 2 px brand bar under the headers while a search runs,
/// sliding across ([`Progress`]).
fn progress_slot<'a>(show: bool) -> Element<'a, Message> {
    if !show {
        return space().width(Fill).height(0).into();
    }
    iced::Element::new(Progress)
}

/// One pass of the bar (`transition={{duration: 1.4, repeat: Infinity}}`).
const PROGRESS_PASS: f32 = 1.4;
/// `.progressBar { width: 30% }` of the track.
const PROGRESS_SHARE: f32 = 0.3;

/// Where the bar's left edge is, in bar widths, `elapsed` seconds into its passes:
/// `animate={{x: ['-100%', '333%']}}` with `ease: 'easeInOut'` (CSS's `cubic-bezier(0.42, 0,
/// 0.58, 1)`, close to the smoothstep used here).
#[must_use]
pub fn progress_offset(elapsed: f32) -> f32 {
    let t = (elapsed / PROGRESS_PASS).fract();
    let eased = t * t * (3.0 - 2.0 * t);
    -1.0 + 4.33 * eased
}

/// The sliding bar: a 2 px track, clipped, the bar 30 % of it.
struct Progress;

/// When the bar started sliding.
struct ProgressTree {
    since: Option<std::time::Instant>,
    now: Option<std::time::Instant>,
}

impl iced::advanced::Widget<Message, Theme, iced::Renderer> for Progress {
    fn tag(&self) -> iced::advanced::widget::tree::Tag {
        iced::advanced::widget::tree::Tag::of::<ProgressTree>()
    }

    fn state(&self) -> iced::advanced::widget::tree::State {
        iced::advanced::widget::tree::State::new(ProgressTree {
            since: None,
            now: None,
        })
    }

    fn size(&self) -> iced::Size<Length> {
        iced::Size::new(Length::Fill, Length::Fixed(PROGRESS_HEIGHT))
    }

    fn layout(
        &mut self,
        _tree: &mut iced::advanced::widget::Tree,
        _renderer: &iced::Renderer,
        limits: &iced::advanced::layout::Limits,
    ) -> iced::advanced::layout::Node {
        iced::advanced::layout::Node::new(limits.resolve(
            Length::Fill,
            Length::Fixed(PROGRESS_HEIGHT),
            iced::Size::ZERO,
        ))
    }

    fn update(
        &mut self,
        tree: &mut iced::advanced::widget::Tree,
        event: &iced::Event,
        _layout: iced::advanced::Layout<'_>,
        _cursor: iced::mouse::Cursor,
        _renderer: &iced::Renderer,
        _clipboard: &mut dyn iced::advanced::Clipboard,
        shell: &mut iced::advanced::Shell<'_, Message>,
        _viewport: &iced::Rectangle,
    ) {
        if let iced::Event::Window(iced::window::Event::RedrawRequested(now)) = event {
            let state: &mut ProgressTree = tree.state.downcast_mut();
            state.since.get_or_insert(*now);
            state.now = Some(*now);
            shell.request_redraw();
        }
    }

    fn draw(
        &self,
        tree: &iced::advanced::widget::Tree,
        renderer: &mut iced::Renderer,
        theme: &Theme,
        _style: &iced::advanced::renderer::Style,
        layout: iced::advanced::Layout<'_>,
        _cursor: iced::mouse::Cursor,
        _viewport: &iced::Rectangle,
    ) {
        use iced::advanced::Renderer as _;
        let state: &ProgressTree = tree.state.downcast_ref();
        let elapsed = match (state.since, state.now) {
            (Some(since), Some(now)) => now.saturating_duration_since(since).as_secs_f32(),
            _ => 0.0,
        };
        let track = layout.bounds();
        let width = track.width * PROGRESS_SHARE;
        let x = track.x + width * progress_offset(elapsed);
        let bar = iced::Rectangle {
            x: x.max(track.x),
            width: (x + width).min(track.x + track.width) - x.max(track.x),
            ..track
        };
        if bar.width <= 0.0 {
            return;
        }
        renderer.fill_quad(
            iced::advanced::renderer::Quad {
                bounds: bar,
                border: iced::border::rounded(1),
                ..iced::advanced::renderer::Quad::default()
            },
            crate::theme::palette::brand_accent(theme),
        );
    }
}

/// `MembersTableEmptyState`: the notice in the middle of the table.
fn empty_state<'a>(notice: String) -> Element<'a, Message> {
    container(crate::theme::fonts::centre_lines(
        text(notice)
            .size(BODY_SIZE)
            .style(|theme: &Theme| text::Style {
                color: Some(theme.colors().text_primary_muted),
            }),
    ))
    .width(Fill)
    .height(Fill)
    .center(Fill)
    .padding(EMPTY_PADDING)
    .into()
}

/// `d LLLL yyyy, HH:mm` ("1 October 2026, 00:00") in `offset`.
#[must_use]
pub fn absolute(at: Timestamp, offset: UtcOffset) -> String {
    let Ok(when) = OffsetDateTime::from_unix_timestamp(at.unix_millis().div_euclid(1000)) else {
        return String::new();
    };
    let when = when.to_offset(offset);
    format!(
        "{} {} {}, {:02}:{:02}",
        when.day(),
        when.month(),
        when.year(),
        when.hour(),
        when.minute()
    )
}

/// [`absolute`] in the locale of `settings`: `en-US` writes [`absolute`]'s form, any other
/// locale its long date and time (`14 novembre 2026 à 18:15`, i18n plan Task 21).
#[must_use]
pub fn absolute_in(at: Timestamp, offset: UtcOffset, settings: TimeSettings) -> String {
    if settings.locale.is_en_us() {
        return absolute(at, offset);
    }
    let Ok(when) = OffsetDateTime::from_unix_timestamp(at.unix_millis().div_euclid(1000)) else {
        return String::new();
    };
    flaxative_core::time::format::styled(when, offset, Style::ShortDateTime, settings)
}

/// `MemberTableRow`: a click opens the profile, a right click or "…" the member menu; the
/// row is highlighted while its menu is open.
fn member_row<'a>(
    app: &'a App,
    guild_id: Snowflake,
    member: &MemberRow,
    media: &'a media::State,
    active: bool,
    last: bool,
    utc_offset: UtcOffset,
    widths: &[f32; 5],
) -> Element<'a, Message> {
    let user_id = member.user;
    let picture = match row_avatar(app, guild_id, user_id) {
        Some(avatar) => avatar::view(
            avatar::source(&media.images, &avatar, false, media.elapsed),
            AVATAR,
            None,
        ),
        None => avatar::view(avatar::Source::Placeholder, AVATAR, None),
    };
    let name_color = member.name_color.map(role_color);
    let name = text(member.name.clone())
        .size(NAME_SIZE)
        .line_height(LineHeight::Relative(1.3))
        .font(FONT_SANS_SEMIBOLD)
        .wrapping(Wrapping::None)
        .style(move |theme: &Theme| text::Style {
            color: Some(name_color.unwrap_or(theme.colors().text_primary)),
        });
    let crown = member.owner.then(|| {
        tooltip_for(
            svg(icons::svg(IconName::Crown))
                .width(CROWN)
                .height(CROWN)
                .style(|theme: &Theme, _| svg::Style {
                    color: Some(theme.colors().status_idle),
                }),
            t(COMMUNITY_OWNER),
            Position::Top,
        )
    });
    let tag = text(member.tag.clone())
        .size(TAG_SIZE)
        .line_height(LineHeight::Relative(1.25))
        .wrapping(Wrapping::None)
        .style(|theme: &Theme| text::Style {
            color: Some(theme.colors().text_tertiary),
        });
    let name_cell: Element<'a, Message> = row![
        picture,
        column![
            row![container(name).clip(true)]
                .push(crown)
                .spacing(NAME_ROW_GAP)
                .align_y(Center),
            container(tag).clip(true),
        ]
        .spacing(INFO_GAP),
    ]
    .spacing(NAME_GAP)
    .align_y(Center)
    .into();

    let time = flaxative_core::selectors::settings_pages::time_settings(app);
    let joined = date_cell(&member.joined, member.joined_at, utc_offset, time);
    let created = date_cell(&member.created, member.created_at, utc_offset, time);
    let method: Element<'a, Message> = container(
        text(member.join_method.clone())
            .size(PILL_SIZE)
            .line_height(Pixels(PILL_LINE))
            .font(FONT_SANS_MEDIUM)
            .wrapping(Wrapping::None)
            .style(|theme: &Theme| text::Style {
                color: Some(theme.colors().text_primary_muted),
            }),
    )
    .padding(PILL_PADDING)
    .clip(true)
    .style(|theme: &Theme| container::Style {
        background: Some(theme.colors().background_secondary.into()),
        border: iced::border::rounded(999),
        ..container::Style::default()
    })
    .into();
    let method: Element<'a, Message> = match &member.join_method_tooltip {
        Some(tooltip) => tooltip_for(method, tooltip, Position::Top).into(),
        None => method,
    };

    let mut roles = Row::new().spacing(ROLES_GAP).align_y(Center);
    if let Some(top) = member.roles.first() {
        roles = roles.push(role_pill(&top.name, top.color));
    }
    if member.more > 0 {
        let overflow = container(
            text(format!("+{}", member.more))
                .size(PILL_SIZE)
                .line_height(Pixels(PILL_LINE))
                .font(FONT_SANS_SEMIBOLD)
                .style(|theme: &Theme| text::Style {
                    color: Some(theme.colors().text_primary_muted),
                }),
        )
        .padding(OVERFLOW_PADDING)
        .style(|theme: &Theme| container::Style {
            background: Some(theme.colors().background_secondary.into()),
            border: iced::border::rounded(ROLE_RADIUS),
            ..container::Style::default()
        });
        roles = roles.push(tooltip_for(
            popout::trigger(overflow, move |bounds| Message::OpenRoles {
                user_id,
                bounds,
            }),
            t(VIEW_ALL_ROLES),
            Position::Top,
        ));
    }

    let more = container(
        svg(icons::svg(IconName::DotsThreeVerticalBold))
            .width(ACTIONS_ICON)
            .height(ACTIONS_ICON)
            .style(move |theme: &Theme, status| svg::Style {
                color: Some(if active || status == svg::Status::Hovered {
                    theme.colors().text_primary
                } else {
                    theme.colors().text_tertiary
                }),
            }),
    )
    .center(Length::Fixed(ACTIONS_BUTTON))
    .style(move |theme: &Theme| container::Style {
        background: Some(
            if active {
                theme.colors().background_secondary_alt
            } else {
                theme.colors().background_secondary
            }
            .into(),
        ),
        border: iced::border::rounded(ACTIONS_BUTTON / 2.0),
        ..container::Style::default()
    });
    let more = popout::trigger(more, move |bounds| Message::RowMore { user_id, bounds });

    let content = cells(
        [name_cell, joined, created, method, roles.into()],
        more,
        Padding::from([0.0, CELL_PADDING]),
        widths,
    )
    .height(ROW_HEIGHT);
    let row = button(content)
        .padding(0)
        .width(Fill)
        .on_press(Message::OpenProfile(user_id))
        .style(move |theme: &Theme, status| button::Style {
            background: (active
                || matches!(status, button::Status::Hovered | button::Status::Pressed))
            .then(|| theme.colors().background_modifier_hover.into()),
            text_color: theme.colors().text_primary,
            ..button::Style::default()
        });
    let row = row_input(
        row.into(),
        move |position| Message::RowMenu { user_id, position },
        None,
    );
    if last {
        row
    } else {
        column![row, rule()].into()
    }
}

/// "Member since" or "Joined Fluxer": the relative time, the date as its tooltip.
fn date_cell<'a>(
    relative: &str,
    at: Timestamp,
    utc_offset: UtcOffset,
    time: TimeSettings,
) -> Element<'a, Message> {
    tooltip_for(
        text(relative.to_owned())
            .size(DATE_SIZE)
            .wrapping(Wrapping::None)
            .style(|theme: &Theme| text::Style {
                color: Some(theme.colors().text_primary_muted),
            }),
        &absolute_in(at, utc_offset, time),
        Position::Top,
    )
    .into()
}

/// `.rolePill`: the role's dot and name on its colour mixed into the table's background.
fn role_pill<'a>(name: &str, color: u32) -> Element<'a, Message> {
    let dot_color = swatch(color);
    let dot = container(space().width(ROLE_DOT).height(ROLE_DOT)).style(move |_: &Theme| {
        container::Style {
            background: Some(dot_color.into()),
            border: iced::border::rounded(ROLE_DOT / 2.0),
            ..container::Style::default()
        }
    });
    container(
        row![
            dot,
            text(name.to_owned())
                .size(PILL_SIZE)
                .line_height(Pixels(PILL_LINE))
                .font(FONT_SANS_MEDIUM)
                .wrapping(Wrapping::None)
                .style(palette::text::default),
        ]
        .spacing(ROLE_GAP)
        .align_y(Center),
    )
    .padding(PILL_PADDING)
    .clip(true)
    .style(move |theme: &Theme| container::Style {
        background: Some(
            if color == 0 {
                theme.colors().background_secondary
            } else {
                mix(
                    role_color(color),
                    theme.colors().background_secondary_alt,
                    80.0,
                )
            }
            .into(),
        ),
        border: iced::border::rounded(ROLE_RADIUS),
        ..container::Style::default()
    })
    .into()
}

/// `MembersTableFooter`: "Rows per page" and its select, the pager at the end.
fn footer<'a>(model: &MembersPageModel, jump: Option<super::Jump>) -> Element<'a, Message> {
    let label = text(t(ROWS_PER_PAGE))
        .size(FOOTER_SIZE)
        .wrapping(Wrapping::None)
        .style(|theme: &Theme| text::Style {
            color: Some(theme.colors().text_primary_muted),
        });
    let select = container(
        row![
            text(model.page_size.to_string())
                .size(BODY_SIZE)
                .width(Fill)
                .style(palette::text::default),
            svg(icons::svg(IconName::CaretDown))
                .width(SELECT_CARET)
                .height(SELECT_CARET)
                .style(|theme: &Theme, _| svg::Style {
                    color: Some(theme.colors().text_tertiary),
                }),
        ]
        .align_y(Center),
    )
    .width(SELECT_WIDTH)
    .height(SELECT_HEIGHT)
    .center_y(SELECT_HEIGHT)
    .padding([0.0, 12.0])
    .style(|theme: &Theme| container::Style {
        background: Some(theme.colors().background_tertiary.into()),
        border: iced::border::rounded(8)
            .width(1.0)
            .color(theme.colors().background_modifier_accent),
        ..container::Style::default()
    });
    let left = row![label, popout::trigger(select, Message::OpenPageSize)]
        .spacing(FOOTER_GAP)
        .align_y(Center);
    let last = model
        .pages
        .iter()
        .rev()
        .find_map(|button| match button {
            PageButton::Page { index, .. } => Some(index + 1),
            PageButton::Ellipsis => None,
        })
        .unwrap_or(1);
    let pages = model.pages.iter().enumerate().fold(
        Row::new().spacing(PAGE_GAP).align_y(Center),
        |pages, (slot, button)| {
            if jump.is_some_and(|open| open.slot == slot) {
                // The left "…" says the first page, the right one the last.
                let left = slot == 1;
                pages.push(jump_field(if left {
                    "1".to_owned()
                } else {
                    last.to_string()
                }))
            } else {
                pages.push(page_button(*button, model.searching, slot))
            }
        },
    );
    let footer = row![left, space().width(Fill), pages]
        .spacing(12)
        .align_y(Center)
        .width(Fill);
    column![
        rule(),
        container(footer).width(Fill).padding(FOOTER_PADDING),
    ]
    .into()
}

/// The page-number field of the pager, focused when it opens.
pub const JUMP_ID: &str = "members-page-jump";
/// `.pageInput { height: 2rem; width: 3.5rem; border-radius: 9999px; font-size: 0.875rem }`.
const JUMP_WIDTH: f32 = 56.0;
const JUMP_HEIGHT: f32 = 32.0;
const JUMP_TEXT: f32 = 14.0;

/// What the page-number field keeps: the digits typed.
#[derive(Clone, Debug, Default)]
struct JumpState {
    value: String,
}

#[derive(Clone, Debug)]
enum JumpEvent {
    Input(String),
    Submit,
    Dismiss,
}

/// `Pagination`'s page-number field in place of a "…" (`.pageInput`): digits only, the
/// first page (left "…") or the last (right "…") as its placeholder; Enter goes to the page
/// typed when it is one, a press elsewhere or Escape closes it (`onBlur`).
fn jump_field<'a>(placeholder: String) -> Element<'a, Message> {
    page_jump_field(JUMP_ID, placeholder, Message::JumpTo)
}

/// [`jump_field`] for any pager: `id` is the field's widget id, `done` the message for the
/// page typed (`None`: closed, or nothing that is a number). The search results' pager has
/// it too (#395).
pub fn page_jump_field<'a, M: 'a>(
    id: &'static str,
    placeholder: String,
    done: impl Fn(Option<u32>) -> M + 'a,
) -> Element<'a, M> {
    Stateful::owned(
        JumpState::default,
        move |state: &JumpState| {
            iced::widget::text_input(&placeholder, &state.value)
                .id(id)
                .on_input(JumpEvent::Input)
                .on_submit(JumpEvent::Submit)
                .size(JUMP_TEXT)
                .align_x(iced::alignment::Horizontal::Center)
                .padding([6.0, 8.0])
                .width(JUMP_WIDTH)
                .style(|theme: &Theme, status| {
                    let colors = theme.colors();
                    let focused =
                        matches!(status, iced::widget::text_input::Status::Focused { .. });
                    iced::widget::text_input::Style {
                        background: colors.background_tertiary.into(),
                        border: iced::border::rounded(JUMP_HEIGHT / 2.0).width(1.0).color(
                            if focused {
                                colors.background_modifier_accent_focus
                            } else {
                                colors.background_modifier_accent
                            },
                        ),
                        icon: colors.text_tertiary,
                        placeholder: colors.text_primary_muted,
                        value: colors.text_primary,
                        selection: colors.text_selection,
                    }
                })
                .into()
        },
        move |state: &mut JumpState, event: JumpEvent| match event {
            JumpEvent::Input(value) => {
                // `type="number"`: digits only.
                if value.chars().all(|c| c.is_ascii_digit()) {
                    state.value = value;
                }
                None
            }
            JumpEvent::Submit => Some(done(state.value.parse().ok())),
            JumpEvent::Dismiss => Some(done(None)),
        },
    )
    .on_press_outside(JumpEvent::Dismiss)
    .dismiss(JumpEvent::Dismiss)
    .into()
}

/// `Pagination`'s page button (the current one in the brand colour) or ellipsis; a "…"
/// opens a page-number field in its place ([`jump_field`]).
fn page_button<'a>(page: PageButton, searching: bool, slot: usize) -> Element<'a, Message> {
    let (label, current, press) = match page {
        PageButton::Page { index, current } => (
            (index + 1).to_string(),
            current,
            (!searching && !current).then_some(Message::Page(index)),
        ),
        PageButton::Ellipsis => (
            "…".to_owned(),
            false,
            (!searching).then_some(Message::OpenJump(slot)),
        ),
    };
    let ellipsis = matches!(page, PageButton::Ellipsis);
    button(
        container(
            text(label)
                .size(PAGE_SIZE_TEXT)
                .font(FONT_SANS_MEDIUM)
                .line_height(LineHeight::Absolute(Pixels(20.0))),
        )
        .center(Fill),
    )
    .width(PAGE_BUTTON)
    .height(PAGE_BUTTON)
    .padding(0)
    .on_press_maybe(press)
    .style(move |theme: &Theme, status| {
        let colors = theme.colors();
        let (background, color) = if current {
            (colors.brand_primary, colors.brand_primary_fill)
        } else if matches!(status, button::Status::Hovered | button::Status::Pressed) {
            (colors.background_modifier_hover, colors.text_primary)
        } else if ellipsis {
            (colors.background_tertiary, colors.text_primary_muted)
        } else {
            (colors.background_tertiary, colors.text_primary)
        };
        button::Style {
            background: Some(background.into()),
            text_color: color,
            border: iced::border::rounded(PAGE_BUTTON / 2.0),
            ..button::Style::default()
        }
    })
    .into()
}
