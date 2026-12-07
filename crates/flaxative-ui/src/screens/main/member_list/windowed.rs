//! A community's member list as a virtual list (member list ranges spec §5.3–§5.6, §7.2): the
//! Activity section when the drawn window reaches it (else a space of its height), a space down
//! to the first row drawn, the rows of the render window ([`drawn_rows`]: the viewport widened
//! to 256 px chunks, one more either side), and a space down to the list's end, inside the
//! list's scrollable. The content is as high as the whole list whatever is loaded, so the rows
//! do not move under the pointer as they arrive; nothing else of the list is in the widget
//! tree (the emoji grid's pattern, `expressions/emoji_grid.rs`).
//!
//! A member row is drawn as the column draws it, centred in its 44 px slot; a header in its
//! 32 px slot; a row the client does not hold as a placeholder ([`skeleton::member_row`]),
//! which takes no hover, no click and no menu. A list that fits its window is laid out
//! exactly as [`column_view`](super::column_view) lays it out.

use std::ops::Range;

use iced::widget::{Column, container, space};
use iced::{Center, Fill};

use super::layout::{Metrics, SLOT};
use super::{
    AVATAR, LIST_PADDING, ListKind, MemberViewport, NAME_LINE_HEIGHT, ROW_GAP, ROW_PADDING,
    ROW_WIDTH, State, activity_section, count_of, group_header, header_icon, list_frame,
    member_row, player_groups,
};
use crate::Element;
use crate::cosmetic_fonts::LoadedFonts;
use crate::screens::main::model::{MemberListModel, RowModel};
use crate::screens::main::{Message, media, status_popout};
use crate::widgets::skeleton::{self, RowMetrics};
use flaxative_core::App;
use fluxer_proto::Snowflake;

/// The rows [`view`] draws for `list` at `viewport` with its `metrics`: the render window
/// ([`Metrics::render`]) cut to the rows built. Never more than the viewport and 512 px either
/// side.
#[must_use]
pub fn drawn_rows(
    list: &MemberListModel,
    metrics: &Metrics<'_>,
    viewport: MemberViewport,
) -> Range<u64> {
    let render = metrics.render(viewport);
    let built = list.built();
    let start = render.start.max(built.start);
    let end = render.end.min(built.end).max(start);
    start..end
}

/// Whether [`view`] draws the Activity section at `viewport`: the list has one and the render
/// window reaches into it (spec §5.6: as today, when the viewport reaches it).
#[must_use]
pub fn section_drawn(metrics: &Metrics<'_>, viewport: MemberViewport) -> bool {
    metrics.top > LIST_PADDING.top && metrics.render_span(viewport).0 < metrics.top
}

/// What a placeholder row is drawn with: the member row's own metrics in its 44 px slot.
#[must_use]
pub fn placeholder_metrics() -> RowMetrics {
    RowMetrics {
        slot: SLOT,
        padding_x: ROW_PADDING.left,
        avatar: AVATAR,
        gap: ROW_GAP,
        name_line: NAME_LINE_HEIGHT,
        status_line: status_popout::LINE_HEIGHT,
        width: ROW_WIDTH,
    }
}

/// The community list `list` at the viewport `state` holds: see the [module documentation](self).
/// A click on a member opens their profile in `guild_id`, a right press their user menu in
/// `guild_id` and `channel_id`, as the column's rows do.
pub fn view<'a>(
    app: &App,
    list: &MemberListModel,
    media: &media::State,
    fonts: &LoadedFonts,
    state: &State,
    guild_id: Option<Snowflake>,
    channel_id: Option<Snowflake>,
) -> Element<'a, Message> {
    let expansion = state.expansion();
    let viewport = state.viewport();
    let metrics = list.metrics(expansion);
    let drawn = drawn_rows(list, &metrics, viewport);
    let mut column = Column::new();
    // The Activity section, or the room it takes.
    let section = metrics.top - LIST_PADDING.top;
    if section > 0.0 {
        column = if section_drawn(&metrics, viewport) {
            let cards = player_groups(&list.players);
            column.push(activity_section(
                &cards,
                count_of(list.players.iter()),
                media,
                expansion,
                guild_id,
                channel_id,
            ))
        } else {
            column.push(space().height(section))
        };
    }
    let above = metrics.row_top(drawn.start) - metrics.top;
    if above > 0.0 {
        column = column.push(space().height(above));
    }
    for row in drawn.clone() {
        let Some(model) = list.row(row) else {
            continue;
        };
        column = column.push(match model {
            RowModel::Header(group) => {
                let header = list.headers.get(*group);
                group_header(
                    header.map_or("", |header| header.label.as_str()),
                    header.map_or(0, |header| header.count),
                    header.and_then(|header| header_icon(header.icon.as_ref(), media)),
                )
            }
            // Centred in its slot (`.virtualRow { align-items: center }`).
            RowModel::Member(member) => container(member_row(
                app,
                member,
                ListKind::Community,
                media,
                fonts,
                guild_id,
                channel_id,
            ))
            .width(Fill)
            .height(SLOT)
            .align_y(Center)
            .into(),
            RowModel::Placeholder => skeleton::member_row(row, placeholder_metrics()),
        });
    }
    let below = metrics.row_top(metrics.total_rows()) - metrics.row_top(drawn.end);
    if below > 0.0 {
        column = column.push(space().height(below));
    }
    list_frame(column.into())
}
