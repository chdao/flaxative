//! The actions under a forum post's starter message (`ForumPostActions.{tsx,module.css}`):
//! "React to post" (the emoji picker on the starter), "Follow"/"Following" (joins or leaves
//! the post) and "Copy post link" (with the toast "Post link copied"). In the side panel and
//! the full view of a post, right after its first message, whose id is the post's.

use flaxative_core::chat::ForumAction;
use flaxative_core::{App, UserAction};
use flaxative_i18n::{msg, t};
use fluxer_proto::{Permissions, Snowflake};
use iced::widget::{column, container, row, rule};
use iced::{Center, Fill, Padding, Rectangle};

use super::small_button;
use crate::Element;
use crate::theme::Theme;
use crate::theme::icons::IconName;
use crate::widgets::popout;

/// `REACT_TO_POST_DESCRIPTOR`.
pub const REACT_TO_POST: &str = msg!("React to post");
/// `FOLLOW_POST_DESCRIPTOR`.
pub const FOLLOW: &str = msg!("Follow");
/// `FOLLOWING_POST_DESCRIPTOR`.
pub const FOLLOWING: &str = msg!("Following");
/// `COPY_POST_LINK_DESCRIPTOR`.
pub const COPY_POST_LINK: &str = msg!("Copy post link");
/// `POST_LINK_COPIED_DESCRIPTOR`.
pub const POST_LINK_COPIED: &str = msg!("Post link copied");

/// The row's height with its padding and border, for the message list's estimates.
pub const HEIGHT: f32 = 8.0 + 34.0 + 12.0 + 1.0;
/// `.actions { margin-inline-end: 1rem }`; it starts under the message's text, after the
/// avatar's gutter (`grid-column: -2 / -1`).
const GUTTER: f32 = 72.0;
const MARGIN_END: f32 = 16.0;

/// What the row shows for a post.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Model {
    pub post: Snowflake,
    /// The starter message the row follows (its id is the post's).
    pub starter: Snowflake,
    /// "React to post": ADD_REACTIONS, and the post is neither locked nor archived.
    pub react: bool,
    /// "Follow" (`Some(false)`) or "Following" (`Some(true)`); `None` when the user may not
    /// join the post.
    pub follow: Option<bool>,
}

/// The actions of `thread` when it is a forum or media post.
#[must_use]
pub fn model(app: &App, thread: Snowflake) -> Option<Model> {
    let forum = super::forum_of(app, thread)?;
    let post = app.chat.threads.by_id.get(&thread)?;
    let me = app.session.user()?.id;
    let metadata = post.thread_metadata.as_ref();
    let locked = metadata.is_some_and(|metadata| metadata.locked);
    let archived = metadata.is_some_and(|metadata| metadata.archived);
    let channel = app.channels.by_id.get(&forum)?;
    let permissions = app.guilds.permissions_in(me, channel);
    let following = post.member.is_some();
    // `canJoinThreadChannel`: not archived, and not locked unless a moderator.
    let can_join = !archived && (!locked || permissions.contains(Permissions::MANAGE_THREADS));
    Some(Model {
        post: thread,
        starter: thread,
        react: permissions.contains(Permissions::ADD_REACTIONS) && !locked && !archived,
        follow: (following || can_join).then_some(following),
    })
}

/// "Follow" or "Following".
#[must_use]
pub fn follow_label(following: bool) -> &'static str {
    t(if following { FOLLOWING } else { FOLLOW })
}

/// What the user did in the row.
#[derive(Clone, Debug, PartialEq)]
pub enum Message {
    /// "React to post", whose button is at `anchor` (window coordinates): the emoji picker
    /// opens there for the starter (`main::update` opens it).
    React { post: Snowflake, anchor: Rectangle },
    /// "Follow" (`true`) or "Following" (`false`, to leave).
    Follow { post: Snowflake, follow: bool },
    /// "Copy post link".
    CopyLink(Snowflake),
}

/// What the store is told; "React to post" tells it nothing (the picker opens).
#[must_use]
pub fn update(message: Message) -> Vec<UserAction> {
    match message {
        Message::React { .. } => Vec::new(),
        Message::Follow { post, follow } => {
            vec![UserAction::Forum(ForumAction::FollowPost(post, follow))]
        }
        Message::CopyLink(post) => vec![UserAction::Forum(ForumAction::CopyPostLink(post))],
    }
}

/// The row: the buttons, then the 1 px `--background-modifier-accent` line under them.
pub fn view<'a>(model: &Model) -> Element<'a, Message> {
    let post = model.post;
    let mut buttons = row![].spacing(8).align_y(Center);
    if model.react {
        buttons = buttons.push(popout::trigger(
            small_button(
                Some(IconName::SmileyBold),
                t(REACT_TO_POST),
                None,
                None,
                false,
                4.0,
            ),
            move |anchor| Message::React { post, anchor },
        ));
    }
    if let Some(following) = model.follow {
        buttons = buttons.push(small_button(
            Some(if following {
                IconName::Check
            } else {
                IconName::BellBold
            }),
            follow_label(following),
            None,
            Some(Message::Follow {
                post,
                follow: !following,
            }),
            false,
            4.0,
        ));
    }
    let copy = small_button(
        Some(IconName::LinkSimpleBold),
        "",
        None,
        Some(Message::CopyLink(post)),
        false,
        4.0,
    );
    buttons = buttons.push(crate::widgets::tooltip::tooltip_for(
        copy,
        t(COPY_POST_LINK),
        iced::widget::tooltip::Position::Top,
    ));
    let line = rule::horizontal(1).style(|theme: &Theme| rule::Style {
        color: theme.colors().background_modifier_accent,
        radius: 0.0.into(),
        fill_mode: rule::FillMode::Full,
        snap: true,
    });
    container(column![
        container(buttons).padding(Padding {
            top: 8.0,
            right: 0.0,
            bottom: 12.0,
            left: 0.0,
        }),
        line
    ])
    .width(Fill)
    .padding(Padding {
        left: GUTTER,
        right: MARGIN_END,
        ..Padding::ZERO
    })
    .into()
}
