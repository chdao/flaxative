//! The search bar in the channel header (`MessageSearchBar.{tsx,module.css}`): 15.25 rem ×
//! 2.25 rem (`--message-search-bar-width`, `--message-search-bar-height`), `--radius-xl`
//! corners, a 1 px `--background-modifier-accent` border on `--background-textarea`; the
//! magnifying glass (1 rem, `--text-tertiary`) 0.5 rem before the text, "Search messages"
//! as the placeholder, and a 1.5 rem clear X once there is text.

use iced::widget::{button, container, row, svg, text_input};
use iced::{Border, Center, Color, Fill, Pixels};

use super::Message;
use crate::Element;
use crate::theme::Theme;
use crate::theme::icons::{self, IconName};

/// `--message-search-bar-width`.
pub const WIDTH: f32 = 244.0;
/// With the thread panel open (`.headerContainerThreadPanelOpen .messageSearchFocusWrapper`):
/// 9 rem, and `--channel-header-action-size` once the header is at most 32 rem wide (#656).
pub const WIDTH_THREAD_PANEL: f32 = 144.0;
pub const WIDTH_COLLAPSED: f32 = 32.0;
/// `--message-search-bar-height`.
pub const HEIGHT: f32 = 36.0;
/// `--message-search-bar-icon-size`.
const ICON: f32 = 16.0;
/// `--message-search-bar-icon-gap`.
const ICON_GAP: f32 = 8.0;
/// `--input-container-padding`.
const PADDING: f32 = 10.0;
/// `.clearButton`: 1.5 rem with a 0.875 rem X.
const CLEAR: f32 = 24.0;
const CLEAR_ICON: f32 = 14.0;
/// The input's text: 0.875 rem.
const TEXT_SIZE: f32 = 14.0;
/// "Search messages" (`SEARCH_MESSAGES_PLACEHOLDER_DESCRIPTOR`).
pub const PLACEHOLDER: &str = "Search messages";

/// The bar's text input: Ctrl+F puts the keyboard focus into it (Daily use 35).
pub const INPUT_ID: &str = "search-bar";

/// The bar with `query` in it.
pub fn view<'a>(query: &str) -> Element<'a, Message> {
    view_width(query, WIDTH)
}

/// The bar `width` wide: at [`WIDTH_COLLAPSED`] only the glass shows, over the input that a
/// click still focuses (the thread panel's narrow header, #656).
pub fn view_width<'a>(query: &str, width: f32) -> Element<'a, Message> {
    let glass = svg(icons::svg(IconName::MagnifyingGlass))
        .width(ICON)
        .height(ICON)
        .style(|theme: &Theme, _| svg::Style {
            color: Some(theme.colors().text_tertiary),
        });
    let input = crate::widgets::text_input::synced_plain(PLACEHOLDER, query)
        .id(INPUT_ID)
        .on_input(Message::Edit)
        .on_submit(Message::Submit)
        .size(TEXT_SIZE)
        .line_height(Pixels(20.0))
        .padding(0)
        .width(Fill)
        .style(|theme: &Theme, _status| {
            let colors = theme.colors();
            text_input::Style {
                background: Color::TRANSPARENT.into(),
                border: Border::default(),
                icon: colors.text_tertiary,
                placeholder: colors.text_tertiary,
                value: colors.text_primary,
                selection: colors.text_selection,
            }
        });
    let clear = (!query.is_empty()).then(|| {
        button(
            container(
                svg(icons::svg(IconName::X))
                    .width(CLEAR_ICON)
                    .height(CLEAR_ICON)
                    .style(|theme: &Theme, status| svg::Style {
                        color: Some(if status == svg::Status::Hovered {
                            theme.colors().text_primary
                        } else {
                            theme.colors().text_tertiary
                        }),
                    }),
            )
            .center(Fill),
        )
        .width(CLEAR)
        .height(CLEAR)
        .padding(0)
        .on_press(Message::Clear)
        .style(|theme: &Theme, status| button::Style {
            background: (status == button::Status::Hovered)
                .then(|| theme.colors().background_modifier_hover.into()),
            border: Border {
                radius: theme.tokens().radii.md.into(),
                ..Border::default()
            },
            ..button::Style::default()
        })
    });
    let collapsed = width <= WIDTH_COLLAPSED;
    let content: Element<'a, Message> = if collapsed {
        iced::widget::stack![input, container(glass).center_x(Fill).center_y(Fill)].into()
    } else {
        row![glass, input]
            .push(clear)
            .spacing(ICON_GAP)
            .align_y(Center)
            .into()
    };
    container(content)
        .width(width)
        .height(HEIGHT)
        .center_y(HEIGHT)
        .padding([0.0, if collapsed { 0.0 } else { PADDING }])
        .clip(true)
        .style(|theme: &Theme| {
            let colors = theme.colors();
            container::Style {
                background: Some(colors.background_textarea.into()),
                border: Border {
                    color: colors.background_modifier_accent,
                    width: 1.0,
                    radius: theme.tokens().radii.xl.into(),
                },
                ..container::Style::default()
            }
        })
        .into()
}
