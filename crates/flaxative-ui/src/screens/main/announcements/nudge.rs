//! The publish nudge (`fork:fluxer_app/src/features/channel/components/CrosspostPublishNudge.{tsx,module.css}`,
//! `channel/state/PublishNudge.ts`): under the user's newest message in an announcement
//! channel that may be published and is not, a pill "Not sent to followers yet." with
//! "Publish" and a dismiss button, then "Don't show again".
//!
//! Which message it is under is the store's
//! ([`crosspost_nudge`](flaxative_core::selectors::crosspost_nudge)); the row of that message
//! draws [`view`] after its content ([`message_row`](crate::widgets::message_row)).

use flaxative_core::selectors::crosspost_nudge;
use flaxative_core::{App, UserAction};
use flaxative_i18n::{msg, t};
use fluxer_proto::Snowflake;
use iced::widget::text::LineHeight;
use iced::widget::{button, container, row, svg, text};
use iced::{Center, Padding, Pixels, border};

use crate::Element;
use crate::theme::Theme;
use crate::theme::fonts::FONT_SANS_MEDIUM;
use crate::theme::icons::{self, IconName};
use crate::theme::tokens::DARK;

/// `SHARE_WITH_FOLLOWERS_DESCRIPTOR`.
pub const LABEL: &str = msg!("Not sent to followers yet.");
/// `PUBLISH_DESCRIPTOR` of the nudge.
pub const PUBLISH: &str = msg!("Publish");
/// `DONT_SHOW_AGAIN_DESCRIPTOR`.
pub const DONT_SHOW_AGAIN: &str = msg!("Don't show again");
/// `DISMISS_DESCRIPTOR`: the X's label.
pub const DISMISS: &str = msg!("Dismiss");

/// `.row { margin-block-start: 0.25rem; gap: 0.25rem 1rem; font-size: 0.875rem;
/// line-height: 1.25rem }`.
const ROW_TOP: f32 = 4.0;
const ROW_GAP: f32 = 16.0;
const TEXT_SIZE: f32 = 14.0;
const LINE: f32 = 20.0;
/// `.pill { padding: 0.375rem 0.625rem; gap: 0.5rem }`.
const PILL_PADDING: Padding = Padding {
    top: 6.0,
    right: 10.0,
    bottom: 6.0,
    left: 10.0,
};
const PILL_GAP: f32 = 8.0;
/// `.icon { width: 1rem }`.
const ICON: f32 = 16.0;
/// `.dismissIcon { width: 1.125rem }`.
const DISMISS_ICON: f32 = 18.0;
/// The height of the nudge, for the list's estimates.
pub const HEIGHT: f32 = ROW_TOP + LINE + 12.0;

/// What the user did on the nudge.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Message {
    /// "Publish" (Shift skips the confirm).
    Publish {
        channel_id: Snowflake,
        message_id: Snowflake,
    },
    /// The X: not for this message again.
    Dismiss,
    /// "Don't show again": never.
    DontShowAgain,
}

/// Whether the nudge shows under `message_id` of `channel_id`.
#[must_use]
pub fn shows(app: &App, channel_id: Snowflake, message_id: Snowflake) -> bool {
    crosspost_nudge(app, channel_id) == Some(message_id)
}

/// What `message` tells the store; `shift` is whether Shift is held.
#[must_use]
pub fn update(message: Message, shift: bool) -> Vec<UserAction> {
    vec![match message {
        Message::Publish {
            channel_id,
            message_id,
        } => UserAction::Crosspost {
            channel_id,
            message_id,
            confirmed: shift,
        },
        Message::Dismiss => UserAction::DismissCrosspostNudge { forever: false },
        Message::DontShowAgain => UserAction::DismissCrosspostNudge { forever: true },
    }]
}

/// The nudge under `message_id`.
pub fn view<'a>(channel_id: Snowflake, message_id: Snowflake) -> Element<'a, Message> {
    let label = |content: &'static str| {
        text(t(content))
            .size(TEXT_SIZE)
            .line_height(LineHeight::Absolute(Pixels(LINE)))
    };
    let icon = svg(icons::svg(IconName::Megaphone))
        .width(ICON)
        .height(ICON)
        .style(|theme: &Theme, _| svg::Style {
            color: Some(theme.colors().text_tertiary),
        });
    let publish = button(label(PUBLISH).font(FONT_SANS_MEDIUM))
        .padding(0)
        .style(|theme: &Theme, _| button::Style {
            background: None,
            text_color: theme.colors().text_link,
            ..button::Style::default()
        })
        .on_press(Message::Publish {
            channel_id,
            message_id,
        });
    let dismiss = button(
        svg(icons::svg(IconName::XCircle))
            .width(DISMISS_ICON)
            .height(DISMISS_ICON)
            .style(|theme: &Theme, status| svg::Style {
                color: Some(match status {
                    svg::Status::Hovered => theme.colors().text_primary,
                    svg::Status::Idle => theme.colors().text_tertiary,
                }),
            }),
    )
    .padding(0)
    .style(|_: &Theme, _| button::Style::default())
    .on_press(Message::Dismiss);
    let pill = container(
        row![icon, label(LABEL), publish, dismiss]
            .spacing(PILL_GAP)
            .align_y(Center),
    )
    .padding(PILL_PADDING)
    .style(|theme: &Theme| container::Style {
        background: Some(theme.colors().background_secondary.into()),
        text_color: Some(theme.colors().text_primary),
        border: border::rounded(DARK.radii.md),
        ..container::Style::default()
    });
    let hide = button(label(DONT_SHOW_AGAIN))
        .padding(0)
        .style(|theme: &Theme, _| button::Style {
            background: None,
            text_color: theme.colors().text_chat_muted,
            ..button::Style::default()
        })
        .on_press(Message::DontShowAgain);
    container(row![pill, hide].spacing(ROW_GAP).align_y(Center))
        .padding(Padding {
            top: ROW_TOP,
            ..Padding::ZERO
        })
        .into()
}
