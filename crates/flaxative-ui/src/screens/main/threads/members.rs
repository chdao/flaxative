//! The "Thread members" popout (`ThreadSidePanel.{tsx,module.css}` `.membersPopout`,
//! `ThreadMembersPanel.tsx` `ThreadMembersList`): 16.5 rem wide, at most 30 rem high, on
//! `--background-secondary` with a `--background-modifier-accent` border, 0.5 rem padding
//! top and bottom. The rows are the store's ([`thread_members`], from the last
//! `THREAD_MEMBER_LIST_UPDATE` of op 14 `thread_member_lists`, subscribed while the popout
//! is open) in "Online — n" and "Offline — n" groups, as the member list draws them. The
//! original offers "Remove from thread" in a member's context menu; this client's member rows
//! have no context menu, so it is a button at the end of a removable member's row. The
//! original's hoisted-role groups are not built (the store's rows carry no roles).

use flaxative_core::chat::thread_admin::MemberRow;
use flaxative_core::selectors::thread_members;
use flaxative_core::{App, Avatar, UserAction};
use flaxative_i18n::{msg, t};
use fluxer_proto::{Snowflake, UserStatus};
use iced::widget::text::Wrapping;
use iced::widget::tooltip::Position;
use iced::widget::{Column, button, container, row, scrollable, svg, text};
use iced::{Center, Fill, Padding, Pixels, border};

use crate::Element;
use crate::screens::main::media::{self, Animate};
use crate::theme::Theme;
use crate::theme::fonts::{FONT_SANS_MEDIUM, FONT_SANS_SEMIBOLD};
use crate::theme::icons::{self, IconName};
use crate::widgets::avatar;
use crate::widgets::message_row;
use crate::widgets::tooltip::tooltip_for;

/// `.membersPopout { width: 16.5rem }`.
pub const WIDTH: f32 = 264.0;
/// `--thread-members-popout-max-height: 30rem`.
pub const MAX_HEIGHT: f32 = 480.0;
/// `REMOVE_FROM_THREAD_DESCRIPTOR`.
pub const REMOVE: &str = msg!("Remove from thread");
pub const ONLINE: &str = msg!("Online");
pub const OFFLINE: &str = msg!("Offline");
const AVATAR: f32 = 32.0;
const NAME_SIZE: f32 = 16.0;
const NAME_LINE: f32 = 20.0;
const GROUP_SIZE: f32 = 14.0;
const OFFLINE_OPACITY: f32 = 0.3;

/// One group of the popout.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Group {
    pub label: &'static str,
    pub rows: Vec<MemberRow>,
}

fn offline(status: &UserStatus) -> bool {
    matches!(status, UserStatus::Offline | UserStatus::Invisible)
}

/// The groups of `thread`'s members; empty until the list came.
#[must_use]
pub fn model(app: &App, thread: Snowflake) -> Vec<Group> {
    let (away, online): (Vec<MemberRow>, Vec<MemberRow>) = thread_members(app, thread)
        .into_iter()
        .partition(|row| offline(&row.status));
    [(ONLINE, online), (OFFLINE, away)]
        .into_iter()
        .filter(|(_, rows)| !rows.is_empty())
        .map(|(label, rows)| Group { label, rows })
        .collect()
}

/// What the user did in the popout.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Message {
    Remove { thread: Snowflake, user: Snowflake },
    Close,
}

/// What the store is told.
#[must_use]
pub fn update(message: Message) -> Vec<UserAction> {
    match message {
        Message::Remove { thread, user } => vec![UserAction::RemoveThreadMember {
            thread_id: thread,
            user_id: user,
        }],
        Message::Close => vec![UserAction::ThreadMembers(None)],
    }
}

fn avatar_of(app: &App, thread: Snowflake, user: Snowflake) -> Avatar {
    let guild = app
        .chat
        .threads
        .by_id
        .get(&thread)
        .and_then(|thread| thread.guild_id);
    match app.users.get(user) {
        Some(partial) => message_row::author_avatar(app, guild, partial),
        None => Avatar::Default(flaxative_core::media_urls::default_avatar_index(user)),
    }
}

/// The popout's card.
pub fn view<'a>(
    app: &App,
    thread: Snowflake,
    groups: &[Group],
    media: &media::State,
) -> Element<'a, Message> {
    let mut list = Column::new().spacing(2);
    for group in groups {
        list = list.push(
            container(
                text(format!("{} — {}", t(group.label), group.rows.len()))
                    .size(GROUP_SIZE)
                    .line_height(Pixels(16.0))
                    .font(FONT_SANS_SEMIBOLD)
                    .style(|theme: &Theme| text::Style {
                        color: Some(theme.colors().text_primary_muted),
                    }),
            )
            .padding(Padding {
                top: 16.0,
                right: 8.0,
                bottom: 4.0,
                left: 16.0,
            }),
        );
        for member in &group.rows {
            list = list.push(member_row(app, thread, member, media));
        }
    }
    container(scrollable(list).height(iced::Shrink))
        .width(WIDTH)
        .max_height(MAX_HEIGHT)
        .padding([8, 0])
        .style(|theme: &Theme| {
            let colors = theme.colors();
            container::Style {
                background: Some(colors.background_secondary.into()),
                text_color: Some(colors.text_primary),
                border: border::rounded(8)
                    .width(1)
                    .color(colors.background_modifier_accent),
                ..container::Style::default()
            }
        })
        .into()
}

fn member_row<'a>(
    app: &App,
    thread: Snowflake,
    member: &MemberRow,
    media: &media::State,
) -> Element<'a, Message> {
    let gone = offline(&member.status);
    let opacity = if gone { OFFLINE_OPACITY } else { 1.0 };
    let source = media.avatar(&avatar_of(app, thread, member.user_id), Animate::No);
    let face = avatar::view_faded(
        source,
        AVATAR,
        (!gone).then(|| member.status.clone()),
        crate::theme::view_color(|colors| colors.background_secondary),
        opacity,
    );
    let name = container(
        text(member.name.clone())
            .size(NAME_SIZE)
            .line_height(Pixels(NAME_LINE))
            .font(FONT_SANS_MEDIUM)
            .wrapping(Wrapping::None)
            .style(move |theme: &Theme| text::Style {
                color: Some(theme.colors().text_chat.scale_alpha(opacity)),
            }),
    )
    .width(Fill)
    .clip(true);
    let crown = member.owner.then(|| {
        svg(icons::svg(IconName::Crown))
            .width(14)
            .height(14)
            .style(move |theme: &Theme, _| svg::Style {
                color: Some(theme.colors().text_warning.scale_alpha(opacity)),
            })
    });
    let remove = member.removable.then(|| {
        tooltip_for(
            button(
                svg(icons::svg(IconName::UserMinusBold))
                    .width(16)
                    .height(16)
                    .style(crate::theme::palette::svg::icon_muted),
            )
            .padding(4)
            .on_press(Message::Remove {
                thread,
                user: member.user_id,
            })
            .style(crate::theme::palette::button::ghost),
            t(REMOVE),
            Position::Left,
        )
    });
    container(
        row![face, name]
            .push(crown)
            .push(remove)
            .spacing(10)
            .align_y(Center),
    )
    .width(Fill)
    .padding([4, 8])
    .into()
}
