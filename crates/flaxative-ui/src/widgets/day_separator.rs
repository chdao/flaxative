//! The line with a date between the messages of two days
//! (`fork:fluxer_app/src/features/channel/components/ChannelDivider.module.css`).

use flaxative_core::time::format::{self, TimeSettings};
use iced::widget::{container, row, text};
use iced::{Center, Fill, Pixels};
use time::{Date, UtcOffset};

use crate::Element;
use crate::theme::Theme;
use crate::theme::fonts::FONT_SANS_MEDIUM;

/// `.container`: height 1.25rem.
const LINE_BOX: f32 = 20.0;
/// The space above and below a date divider (`dividerSpacing` in `ChannelMessageStream.tsx`).
const SPACING: f32 = 16.0;
/// Height of the whole row; the message list needs it before the row is laid out.
pub const HEIGHT: f32 = LINE_BOX + SPACING;
/// `.container`: padding 0 1.25rem.
const PADDING_X: f32 = 20.0;
/// `.line`: height 0.125rem.
const RULE: f32 = 2.0;
/// `.line`: opacity 0.3.
const RULE_OPACITY: f32 = 0.3;
/// `.text`: font-size 0.75rem, padding 0 0.75rem.
const TEXT_SIZE: f32 = 12.0;
const TEXT_PADDING_X: f32 = 12.0;

/// The date as the separator says it: "10 November 2026" (`flaxative_core::time::format::
/// day_label`, which follows no setting; Settings spec §7.4).
#[must_use]
pub fn label(day: Date) -> String {
    format::day_label(day.midnight().assume_utc(), UtcOffset::UTC)
}

/// [`label`] in the locale of `settings` (`format::day_label_in`, i18n plan Task 7): in `en-US`
/// [`label`]'s form, in any other locale its long date (`24 novembre 2026`).
#[must_use]
pub fn label_in(day: Date, settings: TimeSettings) -> String {
    format::day_label_in(day.midnight().assume_utc(), UtcOffset::UTC, settings)
}

/// Draws the separator before the first message of `day`, written in the locale of
/// `settings` ([`label_in`]).
pub fn view<'a, Message: 'a>(day: Date, settings: TimeSettings) -> Element<'a, Message> {
    let rule = || {
        container(iced::widget::space())
            .width(Fill)
            .height(RULE)
            .style(|theme: &Theme| container::Style {
                background: Some(
                    theme
                        .colors()
                        .background_modifier_accent
                        .scale_alpha(RULE_OPACITY)
                        .into(),
                ),
                ..container::Style::default()
            })
    };
    let date = text(label_in(day, settings))
        .size(TEXT_SIZE)
        .line_height(Pixels(LINE_BOX))
        .font(FONT_SANS_MEDIUM)
        .style(|theme: &Theme| text::Style {
            color: Some(theme.colors().text_tertiary),
        });
    container(
        row![
            rule(),
            container(date).padding([0.0, TEXT_PADDING_X]),
            rule()
        ]
        .align_y(Center)
        .height(LINE_BOX),
    )
    .padding(iced::Padding {
        top: SPACING,
        right: PADDING_X,
        bottom: 0.0,
        left: PADDING_X,
    })
    .width(Fill)
    .height(HEIGHT)
    .into()
}
