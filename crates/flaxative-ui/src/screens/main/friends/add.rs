//! The "Add friend" tab (`AddFriendView.{tsx,module.css}`, `AddFriendForm.{tsx,module.css}`):
//! the hero icon, "Add friend", "You can add friends with their username.", the field with
//! "Send request" inside it, and the answer under it.

use flaxative_core::social::{AddFriendModel, AddFriendStatus};
use iced::widget::text::LineHeight;
use iced::widget::{Column, button, column, container, svg, text};
use iced::{Center, Fill, Padding, Pixels};

use super::Message;
use crate::Element;
use crate::theme::fonts::{FONT_SANS_BOLD, FONT_SANS_SEMIBOLD};
use crate::theme::icons::{self, IconName};
use crate::theme::{Theme, palette};

/// `.card { max-width: 30rem; padding: 2rem }`; `.friendRequestContainer { padding: 1.5rem;
/// padding-bottom: 4.5rem }`.
const CARD_MAX_WIDTH: f32 = 480.0;
const CARD_PADDING: f32 = 32.0;
const CONTAINER_PADDING: Padding = Padding {
    top: 24.0,
    right: 24.0,
    bottom: 72.0,
    left: 24.0,
};
/// `.heroIcon { width: 4rem; margin-bottom: 1rem }`.
const HERO: f32 = 64.0;
/// `.title { font-size: 1.5rem; line-height: 2rem; margin-bottom: 0.5rem }`.
const TITLE_SIZE: f32 = 24.0;
const TITLE_LINE: f32 = 32.0;
/// `.subtitle { font-size: 0.9375rem; line-height: 1.375rem; margin-bottom: 1.5rem }`.
const SUBTITLE_SIZE: f32 = 15.0;
const SUBTITLE_LINE: f32 = 22.0;
/// `.errorMessage, .successMessage { margin-top: 0.5rem; font-size: 0.875rem }`.
const STATUS_SIZE: f32 = 14.0;
/// The compact button inside the field (`Button compact`).
const BUTTON_HEIGHT: f32 = 32.0;

/// The tab for `form`, with `input` typed.
pub fn view<'a>(form: &AddFriendModel, input: &str) -> Element<'a, Message> {
    let sending = matches!(form.status, Some(AddFriendStatus::Sending));
    let error = matches!(form.status, Some(AddFriendStatus::Error(_)));
    let mut field = crate::widgets::text_input::input(&form.placeholder, input).padding(Padding {
        top: 10.0,
        right: 136.0,
        bottom: 10.0,
        left: 16.0,
    });
    if !sending {
        field = field.on_input(Message::Input).on_submit(Message::Submit);
    }
    if error {
        field = field.style(|theme: &Theme, status| {
            let mut style = palette::text_input::default(theme, status);
            style.border.color = theme.colors().status_danger;
            style
        });
    }
    let enabled = !sending && !input.trim().is_empty();
    let send = button(crate::theme::fonts::centre_lines(
        text(form.button.clone())
            .size(14)
            .line_height(LineHeight::Absolute(Pixels(16.0)))
            .font(FONT_SANS_SEMIBOLD),
    ))
    .height(BUTTON_HEIGHT)
    .padding([8, 12])
    .on_press_maybe(enabled.then_some(Message::Submit))
    .style(palette::button::primary);
    let form_row = iced::widget::stack![
        field,
        container(send)
            .align_right(Fill)
            .center_y(Fill)
            .padding(Padding {
                right: 4.0,
                ..Padding::ZERO
            }),
    ];
    let status = form.status.as_ref().and_then(|status| match status {
        AddFriendStatus::Sending => None,
        AddFriendStatus::Sent(line) => Some((line.clone(), false)),
        AddFriendStatus::Error(line) => Some((line.clone(), true)),
    });
    let status = status.map(|(line, error)| {
        container(
            text(line)
                .size(STATUS_SIZE)
                .style(move |theme: &Theme| text::Style {
                    color: Some(if error {
                        theme.colors().status_danger
                    } else {
                        theme.colors().status_online
                    }),
                }),
        )
        .padding(Padding {
            top: 8.0,
            ..Padding::ZERO
        })
        .width(Fill)
    });
    let card = column![
        svg(icons::svg(IconName::UserCirclePlus))
            .width(HERO)
            .height(HERO)
            .style(|theme: &Theme, _| svg::Style {
                color: Some(crate::theme::palette::brand_accent(theme)),
            }),
        container(
            text(form.title.clone())
                .size(TITLE_SIZE)
                .line_height(Pixels(TITLE_LINE))
                .font(FONT_SANS_BOLD)
        )
        .padding(Padding {
            top: 16.0,
            bottom: 8.0,
            ..Padding::ZERO
        }),
        container(crate::theme::fonts::centre_lines(
            text(form.description.clone())
                .size(SUBTITLE_SIZE)
                .line_height(Pixels(SUBTITLE_LINE))
                .style(palette::text::secondary)
        ))
        .padding(Padding {
            bottom: 24.0,
            ..Padding::ZERO
        }),
        Column::new().push(form_row).push(status).width(Fill),
    ]
    .align_x(Center);
    container(
        container(card)
            .max_width(CARD_MAX_WIDTH)
            .padding(CARD_PADDING),
    )
    .padding(CONTAINER_PADDING)
    .center(Fill)
    .into()
}
