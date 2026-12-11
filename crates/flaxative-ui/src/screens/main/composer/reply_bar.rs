//! The reply bar on top of the composer box (`ChannelReplyBar.{tsx,module.css}`,
//! `textarea/InputWrapper.module.css` `.composerActionStack`, `.barInner`): "Replying to
//! **{name}**", the "@ On/Off" mention toggle with its tooltip, and "Cancel reply".

use flaxative_i18n::{Arg, Part, msg, t, t_rich};
use iced::widget::tooltip::Position;
use iced::widget::{button, container, row, svg, text};
use iced::{Center, Color, Fill, Padding, border};

use crate::Element;
use crate::theme::fonts::{FONT_SANS, FONT_SANS_SEMIBOLD};
use crate::theme::icons::{self, IconName};
use crate::theme::{Theme, palette};
use crate::widgets::tooltip::tooltip_for;

/// `.composerActionRow .barInner { min-height: 2.25rem }`.
pub const HEIGHT: f32 = 36.0;
/// `.composerActionRow .barInner { padding-inline: 0.75rem 0.375rem }`.
const PADDING_LEFT: f32 = 12.0;
const PADDING_RIGHT: f32 = 6.0;
/// `.text { font-size: 0.8125rem; line-height: 1.25 }`.
const TEXT_SIZE: f32 = 13.0;
/// `.mentionToggle`: 3.5 rem wide, `2rem − 0.25rem` high, 0.75 rem uppercase semibold.
const TOGGLE_WIDTH: f32 = 56.0;
const TOGGLE_HEIGHT: f32 = 28.0;
const TOGGLE_TEXT_SIZE: f32 = 12.0;
/// `.mentionIcon { width: 1rem; margin-inline-end: 0.1875rem }`.
const AT_SIZE: f32 = 16.0;
const AT_GAP: f32 = 3.0;
/// `.closeButton` 2 rem with a 1 rem icon.
const CLOSE_SIZE: f32 = 32.0;
const CLOSE_ICON: f32 = 16.0;
/// `.mentionToggleOn { color: rgb(96 165 250) }`.
const MENTION_ON: Color = palette::BLUE_400;

/// The tooltip of the toggle (`ChannelReplyBar.tsx:46-52`).
pub const TOOLTIP_ON: &str = msg!("Click to disable pinging the user you're replying to.");
pub const TOOLTIP_OFF: &str = msg!("Click to enable pinging the user you're replying to.");
/// "Replying to **{name}**" (`ChannelReplyBar.tsx`, `<Trans>`): the name inside the tag.
pub const REPLYING_TO: &str = msg!("Replying to <0>{authorNickname}</0>");
/// The mention toggle's state, drawn upper case (`.mentionToggle { text-transform: uppercase }`).
const ON: &str = msg!("On");
const OFF: &str = msg!("Off");

/// What the reply bar shows.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ReplyView {
    pub message_id: fluxer_proto::Snowflake,
    /// The author's name as the message list shows it.
    pub author_name: String,
    /// "@ On".
    pub mention: bool,
    /// The toggle shows: not the user's own message, in a guild, not a webhook
    /// (`ChannelReplyBar.tsx:94`).
    pub can_mention: bool,
}

/// What a click on the bar asks for.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Action {
    /// The name: jump to the replied message.
    Jump,
    ToggleMention,
    Cancel,
}

/// `.composerActionStack`'s fill: `color-mix(--background-textarea 84%, --background-tertiary)`.
pub fn stack_background(theme: &Theme) -> Color {
    let colors = theme.colors();
    palette::mix(colors.background_textarea, colors.background_tertiary, 16.0)
}

/// The bar of `reply`.
pub fn view<'a, Message: Clone + 'a>(
    reply: &ReplyView,
    on: impl Fn(Action) -> Message,
) -> Element<'a, Message> {
    // The sentence's pieces in its order: the words in the regular font, the name (the
    // tag) in semibold, as the author's name is shown.
    let mut sentence = row![].align_y(Center);
    for part in t_rich(
        REPLYING_TO,
        &[("authorNickname", Arg::Text(&reply.author_name))],
    ) {
        sentence = sentence.push(match part {
            Part::Text(words) => text(words)
                .size(TEXT_SIZE)
                .font(FONT_SANS)
                .wrapping(text::Wrapping::None),
            Part::Tag(..) => text(reply.author_name.clone())
                .size(TEXT_SIZE)
                .font(FONT_SANS_SEMIBOLD)
                .wrapping(text::Wrapping::None),
        });
    }
    let target = button(sentence)
        .padding(0)
        .on_press(on(Action::Jump))
        .style(|theme: &Theme, _| button::Style {
            text_color: theme.colors().text_primary,
            ..button::Style::default()
        });

    let mut controls = row![].spacing(2.0).align_y(Center);
    if reply.can_mention {
        let mention = reply.mention;
        let color = move |theme: &Theme, status: button::Status| {
            if mention {
                MENTION_ON
            } else if matches!(status, button::Status::Hovered | button::Status::Pressed) {
                theme.colors().text_primary
            } else {
                theme.colors().text_primary_muted
            }
        };
        let label = t(if mention { ON } else { OFF }).to_uppercase();
        let toggle = button(
            container(
                row![
                    svg(icons::svg(IconName::At))
                        .width(AT_SIZE)
                        .height(AT_SIZE)
                        .style(move |theme: &Theme, status| svg::Style {
                            color: Some(color(
                                theme,
                                if matches!(status, svg::Status::Hovered) {
                                    button::Status::Hovered
                                } else {
                                    button::Status::Active
                                }
                            )),
                        }),
                    text(label)
                        .size(TOGGLE_TEXT_SIZE)
                        .font(FONT_SANS_SEMIBOLD)
                        .wrapping(text::Wrapping::None),
                ]
                .spacing(AT_GAP)
                .align_y(Center),
            )
            .center_y(Fill),
        )
        .width(TOGGLE_WIDTH)
        .height(TOGGLE_HEIGHT)
        .padding([0.0, 8.0])
        .on_press(on(Action::ToggleMention))
        .style(move |theme: &Theme, status| button::Style {
            text_color: color(theme, status),
            border: border::rounded(TOGGLE_HEIGHT / 2.0),
            ..button::Style::default()
        });
        let tooltip = t(if mention { TOOLTIP_ON } else { TOOLTIP_OFF });
        controls = controls.push(tooltip_for(toggle, tooltip, Position::Top));
    }
    let close = button(
        container(
            svg(icons::svg(IconName::XCircle))
                .width(CLOSE_ICON)
                .height(CLOSE_ICON)
                .style(|theme: &Theme, status| svg::Style {
                    color: Some(if matches!(status, svg::Status::Hovered) {
                        theme.colors().text_primary
                    } else {
                        theme.colors().text_primary_muted
                    }),
                }),
        )
        .center(CLOSE_SIZE),
    )
    .padding(0)
    .on_press(on(Action::Cancel))
    .style(|_: &Theme, _| button::Style::default());
    controls = controls.push(close);

    container(
        row![container(target).width(Fill), controls]
            .align_y(Center)
            .height(Fill),
    )
    .width(Fill)
    .height(HEIGHT)
    .padding(Padding {
        top: 0.0,
        right: PADDING_RIGHT,
        bottom: 0.0,
        left: PADDING_LEFT,
    })
    .into()
}

/// The text the bar reads, for tests: "Replying to {name}".
#[must_use]
pub fn label(reply: &ReplyView) -> String {
    let mut label = String::new();
    for part in t_rich(
        REPLYING_TO,
        &[("authorNickname", Arg::Text(&reply.author_name))],
    ) {
        match part {
            Part::Text(words) => label.push_str(&words),
            Part::Tag(..) => label.push_str(&reply.author_name),
        }
    }
    label
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn reads_replying_to() {
        let reply = ReplyView {
            message_id: fluxer_proto::Snowflake(1),
            author_name: "ada".to_owned(),
            mention: true,
            can_mention: true,
        };
        assert_eq!(label(&reply), "Replying to ada");
    }
}
