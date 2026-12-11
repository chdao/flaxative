//! The top of a DM's message list, shown once its history reaches the start
//! (`fork:fluxer_app/src/features/channel/components/direct_message/{DMWelcomeSection,GroupDMWelcomeSection,PersonalNotesWelcomeSection}.tsx`
//! and their `.module.css`).
//!
//! ```text
//!              (  80 px  )
//!             Weekend plans                 1.5 rem semibold
//!   Welcome to **Weekend plans**. Add friends to get the group going.   1.125 rem
//!     [Edit group]  [Add friends to group]
//! ```
//!
//! A DM's welcome has the friend request buttons of the relationship
//! (`DMWelcomeSection.tsx:130-205`, the store's `friend_buttons`; Daily use 33): "Send
//! friend request", "Accept" and "Ignore", "Cancel friend request" or "Remove friend", none
//! for a blocked user or a bot. Its mutual communities are not shown: the client has no
//! profile mutuals yet.

use flaxative_core::selectors::DmWelcome;
use flaxative_i18n::{Arg, Part, msg, t, t_rich};
use fluxer_proto::Snowflake;
use iced::widget::text::{Rich, Span, Wrapping};
use iced::widget::{button, column, container, row, svg, text};
use iced::{Center, Fill, Padding, Pixels};

use super::super::media::{self, Animate};
use super::{ADD_FRIENDS_TO_GROUP, Message};
use crate::Element;
use crate::theme::fonts::{FONT_SANS_MEDIUM, FONT_SANS_SEMIBOLD};
use crate::theme::icons::{self, IconName};
use crate::theme::{Theme, palette};
use crate::widgets::avatar;

/// "Edit group" (`GroupDMWelcomeSection.tsx`).
pub const EDIT_GROUP: &str = msg!("Edit group");
/// The personal notes' line (`PersonalNotesWelcomeSection.tsx:65`).
pub const PERSONAL_NOTES: &str = msg!("Your private space for thoughts and reminders");

/// The avatar: 80 px.
pub const AVATAR: f32 = 80.0;
/// `.welcomeSection { padding-top: 4rem; margin: 0 2rem 2rem; gap: 1.5rem }`.
const PADDING: Padding = Padding {
    top: 64.0,
    right: 32.0,
    bottom: 32.0,
    left: 32.0,
};
const GAP: f32 = 24.0;
/// `.profileSection { gap: 1rem }`.
const PROFILE_GAP: f32 = 16.0;
/// `.groupName, .username { font-size: 1.5rem; line-height: 1.25 }`.
const NAME_SIZE: f32 = 24.0;
const NAME_LINE_HEIGHT: f32 = 30.0;
/// `.welcomeText { font-size: 1.125rem; line-height: 1.75rem }`.
const TEXT_SIZE: f32 = 18.0;
const TEXT_LINE_HEIGHT: f32 = 28.0;
/// `.actions { gap: 0.75rem }`; the buttons' icons are 18 px.
const ACTIONS_GAP: f32 = 12.0;
const BUTTON_ICON: f32 = 18.0;
/// `Button small`: 2 rem high.
const SMALL_BUTTON: f32 = 32.0;

/// How high the section is (an estimate for the message list before it is laid out).
pub const HEIGHT: f32 = PADDING.top
    + AVATAR
    + PROFILE_GAP
    + NAME_LINE_HEIGHT
    + GAP
    + TEXT_LINE_HEIGHT
    + GAP
    + crate::widgets::button::HEIGHT
    + PADDING.bottom;

/// The welcome line, as runs of text and whether each is bold: one message of the interface
/// language, the name (its tag) in bold.
#[must_use]
pub fn sentence(welcome: &DmWelcome) -> Vec<(String, bool)> {
    let (message, name) = match welcome {
        DmWelcome::Dm { name, .. } => (
            msg!("Say hi to <0>{displayName}</0>. Your DM starts here."),
            name,
        ),
        DmWelcome::Group { name, .. } => (
            msg!("Welcome to <0>{displayName}</0>. Add friends to get the group going."),
            name,
        ),
        DmWelcome::PersonalNotes => return vec![(t(PERSONAL_NOTES).to_owned(), false)],
    };
    let mut runs = Vec::new();
    runs_of(
        &t_rich(message, &[("displayName", Arg::Text(name))]),
        false,
        &mut runs,
    );
    runs
}

/// The runs of rendered parts: a tag's text is bold.
fn runs_of(parts: &[Part], bold: bool, runs: &mut Vec<(String, bool)>) {
    for part in parts {
        match part {
            Part::Text(text) if !text.is_empty() => runs.push((text.clone(), bold)),
            Part::Text(_) => {}
            Part::Tag(_, inner) => runs_of(inner, true, runs),
        }
    }
}

/// The section for `welcome` of the channel `channel_id`.
pub fn view<'a>(
    channel_id: Snowflake,
    welcome: &DmWelcome,
    status: Option<fluxer_proto::UserStatus>,
    media: &media::State,
) -> Element<'a, Message> {
    let backdrop = crate::theme::view_color(|colors| colors.background_secondary_lighter);
    let (picture, name): (Element<'a, Message>, Option<String>) = match welcome {
        DmWelcome::Dm { avatar, name, .. } => (
            avatar::view_on(media.avatar(avatar, Animate::No), AVATAR, status, backdrop),
            Some(name.clone()),
        ),
        DmWelcome::Group { avatar, name, .. } => (
            super::picture(
                channel_id,
                avatar,
                None,
                AVATAR,
                backdrop,
                media,
                Animate::No,
            ),
            Some(name.clone()),
        ),
        DmWelcome::PersonalNotes => (
            container(
                svg(icons::svg(IconName::PencilSimple))
                    .width(AVATAR / 2.0)
                    .height(AVATAR / 2.0)
                    .style(palette::svg::icon_muted),
            )
            .center(AVATAR)
            .into(),
            None,
        ),
    };
    let name = name.map(|name| {
        text(name)
            .size(NAME_SIZE)
            .line_height(Pixels(NAME_LINE_HEIGHT))
            .font(FONT_SANS_SEMIBOLD)
            .align_x(Center)
    });
    let spans: Vec<Span<'a, (), iced::Font>> = sentence(welcome)
        .into_iter()
        .map(|(run, bold)| {
            let span = Span::new(run);
            if bold {
                span.font(FONT_SANS_SEMIBOLD)
            } else {
                span
            }
        })
        .collect();
    let line = Rich::with_spans(spans)
        .size(TEXT_SIZE)
        .line_height(Pixels(TEXT_LINE_HEIGHT))
        .wrapping(Wrapping::WordOrGlyph);
    // `align_x(Center)` on a one-line right-to-left text draws nothing in iced 0.14 (i18n
    // plan Task 9): there the container centres the line.
    let line: Element<'a, Message> = match flaxative_i18n::direction() {
        flaxative_i18n::Direction::Ltr => line.align_x(Center).width(Fill).into(),
        flaxative_i18n::Direction::Rtl => container(line).center_x(Fill).into(),
    };
    let actions = match welcome {
        DmWelcome::Group { can_add, .. } => Some(
            row![action(
                IconName::NotePencilBold,
                t(EDIT_GROUP),
                false,
                Message::EditGroup(channel_id),
            )]
            .push(can_add.then(|| {
                action(
                    IconName::UserPlusBold,
                    t(ADD_FRIENDS_TO_GROUP),
                    true,
                    Message::AddFriends(channel_id),
                )
            }))
            .spacing(ACTIONS_GAP),
        ),
        DmWelcome::Dm { friend_buttons, .. } if !friend_buttons.is_empty() => Some(
            friend_buttons
                .iter()
                .fold(row![].spacing(ACTIONS_GAP), |buttons, each| {
                    buttons.push(friend_button(each))
                }),
        ),
        _ => None,
    };
    container(
        column![
            column![picture]
                .push(name)
                .spacing(PROFILE_GAP)
                .align_x(Center),
            line,
        ]
        .push(actions)
        .spacing(GAP)
        .align_x(Center)
        .width(Fill),
    )
    .padding(PADDING)
    .width(Fill)
    .into()
}

/// A button of the section: secondary, or primary for "Add friends to group".
fn action<'a>(
    icon: IconName,
    label: &str,
    primary: bool,
    message: Message,
) -> Element<'a, Message> {
    let content = row![
        svg(icons::svg(icon))
            .width(BUTTON_ICON)
            .height(BUTTON_ICON)
            .style(|theme: &Theme, _| svg::Style {
                color: Some(theme.colors().text_primary),
            }),
        text(label.to_owned())
            .size(13)
            .line_height(Pixels(18.0))
            .font(FONT_SANS_MEDIUM),
    ]
    .spacing(8)
    .align_y(Center);
    button(content)
        .height(crate::widgets::button::HEIGHT)
        .padding([7, 12])
        .on_press(message)
        .style(if primary {
            palette::button::primary
        } else {
            palette::button::secondary
        })
        .into()
}

/// A friend button of a DM's welcome (`Button small`): primary, or secondary for Ignore,
/// Cancel and Remove.
fn friend_button<'a>(model: &flaxative_core::social::FriendButton) -> Element<'a, Message> {
    button(
        text(model.label.clone())
            .size(13)
            .line_height(Pixels(18.0))
            .font(FONT_SANS_MEDIUM),
    )
    .height(SMALL_BUTTON)
    .padding([7, 12])
    .on_press(Message::Friend(model.clone()))
    .style(if model.secondary {
        palette::button::secondary
    } else {
        palette::button::primary
    })
    .into()
}
