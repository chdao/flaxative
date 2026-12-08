//! The web app's modal (`fork:fluxer_app/src/features/app/components/dialogs/Modal.{tsx,module.css}`
//! and `ConfirmModal.tsx`): a card in the middle of the window over a dimmed backdrop. A
//! click on the backdrop and Escape close it.
//!
//! [`over`] puts any card over a screen; [`card`] draws the standard one: a header with the
//! title and the close X, the content, and a footer of buttons on the right. The upload
//! modals (Text chat 26) and the confirm modals of the message actions use it.
//! [`card_scrolling`] is the same card kept inside the window as the original's is
//! (`.root { max-height: calc(100svh - 3rem) }`): the header and the footer stay, the content
//! between them scrolls (`Modal.Content` is a `Scroller`, `.content { overflow-y: auto }`)
//! once the card would be taller than the window less [`WINDOW_MARGIN`]; shorter, it is
//! [`card`] exactly.

use iced::advanced::layout::{self, Layout};
use iced::advanced::widget::{Operation, Tree};
use iced::advanced::{Clipboard, Shell, Widget, overlay, renderer};
use iced::widget::scrollable::{Direction, Scrollbar};
use iced::widget::text::LineHeight;
use iced::widget::{
    Row, button, column, container, mouse_area, opaque, row, scrollable, space, stack, svg,
};
use iced::{
    Center, Color, Event, Fill, Length, Padding, Pixels, Point, Rectangle, Shadow, Size, Vector,
    border, mouse,
};

use crate::Element;
use crate::theme::Theme;
use crate::theme::fonts::FONT_SANS_SEMIBOLD;
use crate::theme::icons::{self, IconName};
use crate::theme::palette;

/// `.backdropCentered { background: rgba(0, 0, 0, 0.35) }` (its blur is left out).
pub const BACKDROP: Color = palette::BACKDROP;
/// `.root.small { width: 27.5rem }`.
pub const SMALL: f32 = 440.0;
/// `.root.small:has(.footer) { min-height: 12.5rem }`.
pub const SMALL_MIN_HEIGHT: f32 = 200.0;
/// `.root { border-radius: 0.5rem }`.
const RADIUS: f32 = 8.0;
/// `.layout { padding: 1rem }`; `.content { padding: 0 1rem 1rem }`.
const PADDING: f32 = 16.0;
/// The content's side padding (`.content { padding: 0 1rem }`), for a body sized to the card.
pub const CONTENT_PADDING: f32 = PADDING;
/// `.headerText h3 { font-size: 1.125rem; line-height: 1.25rem }`.
const TITLE_SIZE: f32 = 18.0;
const TITLE_LINE: f32 = 20.0;
/// `.headerInner button { width: 2rem; height: 2rem; padding: 0.25rem }`.
const CLOSE_SIZE: f32 = 32.0;
const CLOSE_ICON: f32 = 24.0;
/// `.layout.footer { gap: 0.5rem }`.
const FOOTER_GAP: f32 = 8.0;
/// `.root.medium { min-height: 25rem }` (its width is 37.5 rem).
pub const MEDIUM_MIN_HEIGHT: f32 = 400.0;
/// `.root { max-height: calc(100svh - 3rem) }`: what a [`card_scrolling`] leaves of the
/// window's height.
pub const WINDOW_MARGIN: f32 = 48.0;
/// The scrolling content's scrollbar: the `Scroller`'s thin thumb, in the content's right
/// padding.
const SCROLLBAR: f32 = 4.0;
/// `.description { font-size: 0.875rem; line-height: 1.4 }`, `--text-primary-muted`.
pub const DESCRIPTION_SIZE: f32 = 14.0;
pub const DESCRIPTION_LINE: f32 = 19.6;

/// `base` with `card` in the middle of a backdrop; a click on the backdrop and Escape
/// publish `close`.
pub fn over<'a, M: Clone + 'a>(
    base: Element<'a, M>,
    card: Element<'a, M>,
    close: M,
) -> Element<'a, M> {
    let layer = stack![
        opaque(
            mouse_area(
                container(space().width(Fill).height(Fill)).style(|_: &Theme| {
                    container::Style {
                        background: Some(BACKDROP.into()),
                        ..container::Style::default()
                    }
                })
            )
            .on_press(close.clone())
        ),
        container(opaque(card)).center(Fill),
    ];
    stack![
        // Nothing of the screen under the modal floats over it (#646, #660).
        crate::widgets::covered::covered(base),
        crate::screens::main::screenshare::picker::on_escape(layer.into(), Some(close))
    ]
    .into()
}

/// The standard card, `width` wide: `title` with the close X (when `close` is given) over
/// `content`, and `footer` (buttons, right-aligned) under it.
pub fn card<'a, M: Clone + 'a>(
    title: &str,
    close: Option<M>,
    content: Element<'a, M>,
    footer: Vec<Element<'a, M>>,
    width: f32,
) -> Element<'a, M> {
    let footer = (!footer.is_empty()).then(|| {
        container(Row::with_children(footer).spacing(FOOTER_GAP))
            .width(Fill)
            .align_right(Fill)
            .padding(PADDING)
    });
    layout(
        header(title, close),
        content,
        footer.map(Element::from),
        width,
    )
}

/// [`card`] whose content scrolls between the header and the footer when the card would not
/// fit the window ([`WINDOW_MARGIN`]); `min_height` is the root's (`.root.medium {
/// min-height: 25rem }`), the content's area growing to reach it.
pub fn card_scrolling<'a, M: Clone + 'a>(
    title: &str,
    close: Option<M>,
    content: Element<'a, M>,
    footer: Vec<Element<'a, M>>,
    width: f32,
    min_height: f32,
) -> Element<'a, M> {
    let footer: Element<'a, M> = if footer.is_empty() {
        space().width(Fill).height(0).into()
    } else {
        container(Row::with_children(footer).spacing(FOOTER_GAP))
            .width(Fill)
            .align_right(Fill)
            .padding(PADDING)
            .into()
    };
    let body = scrollable(container(content).width(Fill).padding(Padding {
        top: 0.0,
        right: PADDING,
        bottom: PADDING,
        left: PADDING,
    }))
    .direction(Direction::Vertical(
        Scrollbar::new().width(SCROLLBAR).scroller_width(SCROLLBAR),
    ))
    .height(Length::Shrink)
    .style(palette::scrollable::default);
    let sections = Sections {
        parts: [
            container(header(title, close))
                .padding(PADDING)
                .width(Fill)
                .into(),
            body.into(),
            footer,
        ],
        min_height,
    };
    container(Element::new(sections))
        .width(width)
        .style(card_style)
        .into()
}

/// A card's header, content and footer, one under the other: the header and the footer
/// take what they need, the content what is left of the window's height less
/// [`WINDOW_MARGIN`] (a `Shrink` scrollable scrolls past that); the whole is at least
/// `min_height` high, the content's area growing.
struct Sections<'a, M> {
    parts: [Element<'a, M>; 3],
    min_height: f32,
}

impl<M> Widget<M, Theme, iced::Renderer> for Sections<'_, M> {
    fn children(&self) -> Vec<Tree> {
        self.parts.iter().map(Tree::new).collect()
    }

    fn diff(&self, tree: &mut Tree) {
        tree.diff_children(&self.parts);
    }

    fn size(&self) -> Size<Length> {
        Size::new(Length::Fill, Length::Shrink)
    }

    fn layout(
        &mut self,
        tree: &mut Tree,
        renderer: &iced::Renderer,
        limits: &layout::Limits,
    ) -> layout::Node {
        let max = limits.max();
        let width = max.width;
        let tallest = (max.height - WINDOW_MARGIN).max(0.0);
        let [header, body, footer] = &mut self.parts;
        let [header_tree, body_tree, footer_tree] = tree.children.as_mut_slice() else {
            return layout::Node::new(Size::new(width, 0.0));
        };
        let part = |height: f32| layout::Limits::new(Size::ZERO, Size::new(width, height));
        let header = header
            .as_widget_mut()
            .layout(header_tree, renderer, &part(tallest));
        let footer = footer
            .as_widget_mut()
            .layout(footer_tree, renderer, &part(tallest));
        let fixed = header.size().height + footer.size().height;
        let room = (tallest - fixed).max(0.0);
        let body = body
            .as_widget_mut()
            .layout(body_tree, renderer, &part(room));
        // `.content { flex: 1 1 auto }`: the content's area grows to the root's minimum.
        let area = body
            .size()
            .height
            .max((self.min_height - fixed).min(room))
            .max(0.0);
        let top = header.size().height;
        let body = body.move_to(Point::new(0.0, top));
        let footer = footer.move_to(Point::new(0.0, top + area));
        layout::Node::with_children(
            Size::new(width, top + area + footer.size().height),
            vec![header, body, footer],
        )
    }

    fn operate(
        &mut self,
        tree: &mut Tree,
        layout: Layout<'_>,
        renderer: &iced::Renderer,
        operation: &mut dyn Operation,
    ) {
        operation.container(None, layout.bounds());
        operation.traverse(&mut |operation| {
            for ((part, state), layout) in self
                .parts
                .iter_mut()
                .zip(&mut tree.children)
                .zip(layout.children())
            {
                part.as_widget_mut()
                    .operate(state, layout, renderer, operation);
            }
        });
    }

    fn update(
        &mut self,
        tree: &mut Tree,
        event: &Event,
        layout: Layout<'_>,
        cursor: mouse::Cursor,
        renderer: &iced::Renderer,
        clipboard: &mut dyn Clipboard,
        shell: &mut Shell<'_, M>,
        viewport: &Rectangle,
    ) {
        for ((part, state), layout) in self
            .parts
            .iter_mut()
            .zip(&mut tree.children)
            .zip(layout.children())
        {
            part.as_widget_mut().update(
                state, event, layout, cursor, renderer, clipboard, shell, viewport,
            );
        }
    }

    fn mouse_interaction(
        &self,
        tree: &Tree,
        layout: Layout<'_>,
        cursor: mouse::Cursor,
        viewport: &Rectangle,
        renderer: &iced::Renderer,
    ) -> mouse::Interaction {
        self.parts
            .iter()
            .zip(&tree.children)
            .zip(layout.children())
            .map(|((part, state), layout)| {
                part.as_widget()
                    .mouse_interaction(state, layout, cursor, viewport, renderer)
            })
            .max()
            .unwrap_or_default()
    }

    fn draw(
        &self,
        tree: &Tree,
        renderer: &mut iced::Renderer,
        theme: &Theme,
        style: &renderer::Style,
        layout: Layout<'_>,
        cursor: mouse::Cursor,
        viewport: &Rectangle,
    ) {
        for ((part, state), layout) in self.parts.iter().zip(&tree.children).zip(layout.children())
        {
            if let Some(visible) = layout.bounds().intersection(viewport) {
                part.as_widget()
                    .draw(state, renderer, theme, style, layout, cursor, &visible);
            }
        }
    }

    fn overlay<'b>(
        &'b mut self,
        tree: &'b mut Tree,
        layout: Layout<'b>,
        renderer: &iced::Renderer,
        viewport: &Rectangle,
        translation: Vector,
    ) -> Option<overlay::Element<'b, M, Theme, iced::Renderer>> {
        overlay::from_children(
            &mut self.parts,
            tree,
            layout,
            renderer,
            viewport,
            translation,
        )
    }
}

/// The standard card with `Modal.Footer stretchButtons`
/// (`.layout.footer.stretchButtons { flex-direction: column; align-items: stretch }`):
/// `buttons` one under the other, each as wide as the card, the first on top.
pub fn card_stacked<'a, M: Clone + 'a>(
    title: &str,
    close: Option<M>,
    content: Element<'a, M>,
    buttons: Vec<iced::widget::Button<'a, M, Theme>>,
    width: f32,
) -> Element<'a, M> {
    let footer = (!buttons.is_empty()).then(|| {
        container(
            iced::widget::Column::with_children(
                buttons.into_iter().map(|button| button.width(Fill).into()),
            )
            .spacing(FOOTER_GAP),
        )
        .width(Fill)
        .padding(PADDING)
        .into()
    });
    layout(header(title, close), content, footer, width)
}

/// The header: `title` and, when `close` is given, the X.
fn header<'a, M: Clone + 'a>(title: &str, close: Option<M>) -> Element<'a, M> {
    let title = iced::widget::text(title.to_owned())
        .size(TITLE_SIZE)
        .line_height(LineHeight::Absolute(Pixels(TITLE_LINE)))
        .font(FONT_SANS_SEMIBOLD)
        .style(|theme: &Theme| iced::widget::text::Style {
            color: Some(theme.colors().text_primary),
        })
        .width(Fill);
    let mut header = row![title].align_y(Center);
    if let Some(close) = close {
        header = header.push(close_button(close));
    }
    header.into()
}

/// The card around a header, its content and its footer.
fn layout<'a, M: 'a>(
    header: Element<'a, M>,
    content: Element<'a, M>,
    footer: Option<Element<'a, M>>,
    width: f32,
) -> Element<'a, M> {
    let body = column![
        container(header).padding(PADDING).width(Fill),
        container(content).width(Fill).padding(Padding {
            top: 0.0,
            right: PADDING,
            bottom: PADDING,
            left: PADDING,
        }),
    ]
    .push(footer);
    container(body).width(width).style(card_style).into()
}

/// `Modal.Description`: the text of a confirm or error modal.
pub fn description<'a, M: 'a>(content: String) -> Element<'a, M> {
    iced::widget::text(content)
        .size(DESCRIPTION_SIZE)
        .line_height(LineHeight::Absolute(Pixels(DESCRIPTION_LINE)))
        .style(|theme: &Theme| iced::widget::text::Style {
            color: Some(theme.colors().text_primary_muted),
        })
        .into()
}

/// `.root`: `--background-secondary`, a `--background-header-secondary` border, the
/// shadow.
pub fn card_style(theme: &Theme) -> container::Style {
    let colors = theme.colors();
    container::Style {
        background: Some(colors.background_secondary.into()),
        border: border::rounded(RADIUS)
            .width(1.0)
            .color(colors.background_header_secondary),
        shadow: Shadow {
            color: palette::shadow(0.25),
            offset: Vector::new(0.0, 8.0),
            blur_radius: 24.0,
        },
        text_color: Some(colors.text_primary),
        ..container::Style::default()
    }
}

/// The header's X: `--text-primary-muted` at half opacity, `--text-primary` on a
/// `--background-modifier-hover` when hovered.
fn close_button<'a, M: Clone + 'a>(close: M) -> Element<'a, M> {
    button(
        svg(icons::svg(IconName::X))
            .width(CLOSE_ICON)
            .height(CLOSE_ICON)
            .style(|theme: &Theme, status| {
                let colors = theme.colors();
                svg::Style {
                    color: Some(match status {
                        svg::Status::Hovered => colors.text_primary,
                        svg::Status::Idle => colors.text_primary_muted.scale_alpha(0.5),
                    }),
                }
            }),
    )
    .width(CLOSE_SIZE)
    .height(CLOSE_SIZE)
    .padding(4.0)
    .style(|theme: &Theme, status| button::Style {
        background: matches!(status, button::Status::Hovered | button::Status::Pressed)
            .then(|| theme.colors().background_modifier_hover.into()),
        border: border::rounded(4.0),
        ..button::Style::default()
    })
    .on_press(close)
    .into()
}
