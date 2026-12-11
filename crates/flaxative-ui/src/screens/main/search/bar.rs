//! The search bar in the channel header (`MessageSearchBar.{tsx,module.css}`): 15.25 rem ×
//! 2.25 rem (`--message-search-bar-width`, `--message-search-bar-height`), `--radius-xl`
//! corners, a 1 px `--background-modifier-accent` border on `--background-textarea`; the
//! magnifying glass (1 rem, `--text-tertiary`) 0.5 rem before the text, "Search messages"
//! as the placeholder, and a 1.5 rem clear X once there is text. The glass is a button with
//! the scope's badge on its corner (`.scopeButton`, `.scopeBadge`: 0.75 rem, an 8 px icon of
//! the scope) that opens the scope menu under the bar (#395).

use flaxative_i18n::{msg, t, tf};
use iced::widget::tooltip::Position;
use iced::widget::{button, container, row, stack, svg, text_input};
use iced::{Border, Center, Color, Fill, Padding, Pixels};

use super::{Menu, Message};
use crate::Element;
use crate::theme::Theme;
use crate::theme::icons::{self, IconName};
use crate::widgets::tooltip::tooltip_for;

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
pub const PLACEHOLDER: &str = msg!("Search messages");

/// `.scopeBadge`: 0.75 rem, 0.25 rem out of the glass's bottom left corner.
const BADGE: f32 = 12.0;
const BADGE_OUT: f32 = 4.0;
/// The badge's icon (`size={remFromPx(8)}`).
const BADGE_ICON: f32 = 8.0;

/// The bar's text input: Ctrl+F puts the keyboard focus into it (Daily use 35).
pub const INPUT_ID: &str = "search-bar";

/// The scope the glass's badge shows: its icon and label, and whether its menu is open.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Scope {
    pub icon: IconName,
    pub label: &'static str,
    pub open: bool,
}

/// The scope of `app`'s search for the bar: the menu's option for the chosen scope, else
/// its first (`activeScopeOption`).
#[must_use]
pub fn scope(app: &flaxative_core::App, open: bool) -> Option<Scope> {
    let options = super::results::scope_options(app);
    let (scope, label) = options
        .iter()
        .find(|(scope, _)| *scope == app.chat.search.scope)
        .or_else(|| options.first())
        .copied()?;
    Some(Scope {
        icon: super::results::scope_icon(scope),
        label,
        open,
    })
}

/// "Search scope: {label}" (`SEARCH_SCOPE_DESCRIPTOR`).
#[must_use]
pub fn scope_tooltip(label: &str) -> String {
    tf!(msg!("Search scope: {label}"), label = label)
}

/// The bar with `query` in it.
pub fn view<'a>(query: &str) -> Element<'a, Message> {
    view_width(query, WIDTH, None)
}

/// The glass, with the scope's badge and its menu button when there is a scope.
fn glass<'a>(scope: Option<Scope>) -> Element<'a, Message> {
    let open = scope.is_some_and(|scope| scope.open);
    let icon = move |hovered: bool| {
        svg(icons::svg(IconName::MagnifyingGlass))
            .width(ICON)
            .height(ICON)
            .style(move |theme: &Theme, _| svg::Style {
                color: Some(if hovered || open {
                    theme.colors().text_primary
                } else {
                    theme.colors().text_tertiary
                }),
            })
    };
    let Some(scope) = scope else {
        return icon(false).into();
    };
    let badge = container(
        svg(icons::svg(scope.icon))
            .width(BADGE_ICON)
            .height(BADGE_ICON)
            .style(move |theme: &Theme, status| svg::Style {
                color: Some(if open || status == svg::Status::Hovered {
                    theme.colors().text_primary
                } else {
                    theme.colors().text_primary_muted
                }),
            }),
    )
    .center(BADGE)
    .style(move |theme: &Theme| {
        let colors = theme.colors();
        container::Style {
            background: Some(
                if open {
                    colors.background_secondary_alt
                } else {
                    colors.background_secondary
                }
                .into(),
            ),
            border: Border {
                color: colors.background_modifier_accent,
                width: 1.0,
                radius: theme.tokens().radii.sm.into(),
            },
            ..container::Style::default()
        }
    });
    // The badge hangs out of the glass's bottom left corner (`inset-inline-start: -0.25rem`,
    // `bottom: -0.25rem`): the button is that much larger, the glass at its top right.
    let face = stack![
        container(icon(false)).padding(Padding {
            left: BADGE_OUT,
            ..Padding::ZERO
        }),
        container(badge).padding(Padding {
            top: ICON + BADGE_OUT - BADGE,
            ..Padding::ZERO
        }),
    ];
    let button = button(face)
        .padding(0)
        .on_press(Message::OpenMenu(Menu::BarScope))
        .style(|_: &Theme, _| button::Style::default());
    tooltip_for(button, &scope_tooltip(scope.label), Position::Bottom).into()
}

/// The bar `width` wide: at [`WIDTH_COLLAPSED`] only the glass shows, over the input that a
/// click still focuses (the thread panel's narrow header, #656). With a `scope`, the glass
/// is the scope menu's button with its badge, but at the collapsed width.
pub fn view_width<'a>(query: &str, width: f32, scope: Option<Scope>) -> Element<'a, Message> {
    let input = crate::widgets::text_input::synced_plain(t(PLACEHOLDER), query)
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
        iced::widget::stack![input, container(glass(None)).center_x(Fill).center_y(Fill)].into()
    } else {
        row![glass(scope), input]
            .push(clear)
            .spacing(ICON_GAP)
            .align_y(Center)
            .into()
    };
    container(content)
        .width(width)
        .height(HEIGHT)
        .center_y(HEIGHT)
        .padding(Padding {
            top: 0.0,
            bottom: 0.0,
            left: if collapsed {
                0.0
            } else if scope.is_some() {
                PADDING - BADGE_OUT
            } else {
                PADDING
            },
            right: if collapsed { 0.0 } else { PADDING },
        })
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
