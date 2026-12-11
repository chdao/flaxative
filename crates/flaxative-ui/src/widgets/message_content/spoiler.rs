//! The cover over a spoilered attachment (`fork:fluxer_app/src/features/app/components/shared/SpoilerOverlay.tsx`
//! and `.module.css`; `feat/messaging/utils/SpoilerUtils.ts` for when it shows).
//!
//! The content under the cover is not drawn at all (`visibility: hidden`, not a blur): the
//! cover is `--spoiler-overlay-color` over the chat surface with an uppercase "Spoiler" pill
//! in the middle, `--spoiler-overlay-hover-color` while hovered. A click reveals it.

use flaxative_i18n::{msg, t};
use fluxer_proto::models::RenderSpoilers;
use iced::widget::text::LineHeight;
use iced::widget::{button, center, container, text};
use iced::{Length, Pixels, border};

use crate::Element;
use crate::theme::Theme;
use crate::theme::fonts::FONT_SANS_SEMIBOLD;

/// The pill's text (`SPOILER_DESCRIPTOR`), drawn uppercase.
pub const LABEL: &str = msg!("Spoiler");
/// `--radius-md` of the cover, `--radius-sm` of the pill.
const RADIUS: f32 = 8.0;
const PILL_RADIUS: f32 = 4.0;
/// `.overlayLabel`: padding 0.25 rem 0.5 rem; 1 rem text with `letter-spacing: 0.03em`.
const PILL_PADDING: [f32; 2] = [4.0, 8.0];
const LABEL_SIZE: f32 = 14.0;

/// Whether a spoiler is covered (`useSpoilerState`): never with "Always", not for
/// moderators (`MANAGE_MESSAGES` in the channel) with "If moderator", else until revealed.
#[must_use]
pub fn hidden(setting: RenderSpoilers, moderator: bool, is_spoiler: bool, revealed: bool) -> bool {
    if !is_spoiler || revealed {
        return false;
    }
    match setting {
        RenderSpoilers::Always => false,
        RenderSpoilers::IfModerator => !moderator,
        RenderSpoilers::OnClick => true,
    }
}

/// The cover, `width` × `height`; a click sends `on_reveal`.
pub fn cover<'a, Message: Clone + 'a>(
    width: impl Into<Length>,
    height: impl Into<Length>,
    on_reveal: Message,
) -> Element<'a, Message> {
    let pill = container(
        text(t(LABEL).to_uppercase())
            .size(LABEL_SIZE)
            .line_height(LineHeight::Absolute(Pixels(20.0)))
            .font(FONT_SANS_SEMIBOLD),
    )
    .padding(PILL_PADDING)
    .style(|theme: &Theme| container::Style {
        background: Some(theme.colors().background_secondary.scale_alpha(0.3).into()),
        border: border::rounded(PILL_RADIUS),
        text_color: Some(theme.colors().text_primary),
        ..container::Style::default()
    });
    button(center(pill))
        .width(width)
        .height(height)
        .padding(0)
        .style(|theme: &Theme, status| {
            let colors = theme.colors();
            button::Style {
                background: Some(
                    match status {
                        button::Status::Hovered | button::Status::Pressed => {
                            colors.spoiler_overlay_hover_color
                        }
                        button::Status::Active | button::Status::Disabled => {
                            colors.spoiler_overlay_color
                        }
                    }
                    .into(),
                ),
                text_color: colors.text_primary,
                border: border::rounded(RADIUS),
                ..button::Style::default()
            }
        })
        .on_press(on_reveal)
        .into()
}

/// `content` laid out but not drawn and not taking input (`visibility: hidden`): what a
/// [`cover`] stacked over it hides keeps its size.
pub fn invisible<'a, M: 'a>(content: Element<'a, M>) -> Element<'a, M> {
    Element::new(Invisible { content })
}

struct Invisible<'a, M> {
    content: Element<'a, M>,
}

impl<M> iced::advanced::Widget<M, Theme, iced::Renderer> for Invisible<'_, M> {
    fn tag(&self) -> iced::advanced::widget::tree::Tag {
        self.content.as_widget().tag()
    }

    fn state(&self) -> iced::advanced::widget::tree::State {
        self.content.as_widget().state()
    }

    fn children(&self) -> Vec<iced::advanced::widget::Tree> {
        self.content.as_widget().children()
    }

    fn diff(&self, tree: &mut iced::advanced::widget::Tree) {
        self.content.as_widget().diff(tree);
    }

    fn size(&self) -> iced::Size<Length> {
        self.content.as_widget().size()
    }

    fn size_hint(&self) -> iced::Size<Length> {
        self.content.as_widget().size_hint()
    }

    fn layout(
        &mut self,
        tree: &mut iced::advanced::widget::Tree,
        renderer: &iced::Renderer,
        limits: &iced::advanced::layout::Limits,
    ) -> iced::advanced::layout::Node {
        self.content.as_widget_mut().layout(tree, renderer, limits)
    }

    fn draw(
        &self,
        _tree: &iced::advanced::widget::Tree,
        _renderer: &mut iced::Renderer,
        _theme: &Theme,
        _style: &iced::advanced::renderer::Style,
        _layout: iced::advanced::Layout<'_>,
        _cursor: iced::mouse::Cursor,
        _viewport: &iced::Rectangle,
    ) {
    }
}
