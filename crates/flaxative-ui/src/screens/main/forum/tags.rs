//! Tag pills (`ForumTagPill.tsx`, `Forum.module.css` `.tag`, `.tagButton`, `.tagSelected`,
//! `.tagClear`): the tag's emoji before its name; as a button, toggled (brand colour while
//! selected), half transparent when disabled, with "Only moderators can apply this tag." over
//! a moderated tag.

use flaxative_i18n::{msg, t};
use fluxer_proto::models::ForumTag;
use iced::widget::{button, container, row, text};
use iced::{Center, Padding, Pixels, border};

use super::glyph;
use crate::Element;
use crate::theme::Theme;
use crate::theme::fonts::FONT_SANS_SEMIBOLD;
use crate::theme::icons::IconName;
use crate::widgets::emoji::{self, EmojiImages};
use crate::widgets::message_content::reactions::{from_reaction, to_widget_emoji};

/// `MODERATED_TAG_HINT_DESCRIPTOR`.
pub const MODERATED_HINT: &str = msg!("Only moderators can apply this tag.");

/// `.tag { max-width: 12rem }`.
pub const MAX_WIDTH: f32 = 192.0;
/// `.tag { padding: 0.125rem 0.5rem }`, inside its 1 px border.
const PADDING: Padding = Padding {
    top: 1.0,
    right: 7.0,
    bottom: 1.0,
    left: 7.0,
};
/// `.tag { border-radius: 1rem }`.
const RADIUS: f32 = 16.0;
/// `.tag { font-size: 0.75rem; line-height: 1.25rem; gap: 0.25rem }`.
const SIZE: f32 = 12.0;
const LINE: f32 = 20.0;
const GAP: f32 = 4.0;
/// `.emoji { width: 1rem; height: 1rem }`.
const EMOJI: f32 = 16.0;

/// The colours of a pill: background, border, text.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct PillColors {
    pub background: iced::Color,
    pub border: iced::Color,
    pub text: iced::Color,
}

/// `.tag`, `.tagButton:hover`, `.tagSelected`.
#[must_use]
pub fn pill_colors(theme: &Theme, selected: bool, hovered: bool) -> PillColors {
    let colors = theme.colors();
    if selected {
        PillColors {
            background: colors.brand_primary,
            border: colors.brand_primary,
            text: colors.text_on_brand_primary,
        }
    } else if hovered {
        PillColors {
            background: colors.background_modifier_hover,
            border: colors.background_modifier_accent,
            text: colors.text_primary,
        }
    } else {
        PillColors {
            background: colors.background_secondary_alt,
            border: colors.background_modifier_accent,
            text: colors.text_secondary,
        }
    }
}

/// The content of a pill: emoji and name.
fn content<'a, M: 'a>(tag: &ForumTag, images: Option<EmojiImages<'_>>) -> Element<'a, M> {
    let emoji = tag.emoji().map(|reaction| {
        let emoji = to_widget_emoji(&from_reaction(&reaction));
        match images {
            Some(images) => emoji::view(&emoji, EMOJI, &images, false),
            None => match emoji {
                emoji::EmojiRef::Unicode(glyph) => text(glyph).size(EMOJI * 0.8).into(),
                emoji::EmojiRef::Custom { .. } => {
                    iced::widget::space().width(EMOJI).height(EMOJI).into()
                }
            },
        }
    });
    row![]
        .push(emoji)
        .push(
            text(tag.name.clone())
                .size(SIZE)
                .line_height(Pixels(LINE))
                .font(FONT_SANS_SEMIBOLD)
                .wrapping(iced::widget::text::Wrapping::None),
        )
        .spacing(GAP)
        .align_y(Center)
        .into()
}

/// A tag as a pill: a button when `on_press` is given, else a plain label.
pub fn pill<'a, M: Clone + 'a>(
    tag: &ForumTag,
    selected: bool,
    on_press: Option<M>,
    images: Option<EmojiImages<'_>>,
) -> Element<'a, M> {
    pill_with(tag, selected, on_press, false, images)
}

/// [`pill`], disabled (half transparent) when `disabled`.
pub fn pill_with<'a, M: Clone + 'a>(
    tag: &ForumTag,
    selected: bool,
    on_press: Option<M>,
    disabled: bool,
    images: Option<EmojiImages<'_>>,
) -> Element<'a, M> {
    let inner = container(content(tag, images))
        .max_width(MAX_WIDTH)
        .clip(true);
    let element: Element<'a, M> = if on_press.is_none() && !disabled {
        container(inner)
            .padding(PADDING)
            .style(move |theme: &Theme| {
                let colors = pill_colors(theme, selected, false);
                container::Style {
                    background: Some(colors.background.into()),
                    text_color: Some(colors.text),
                    border: border::rounded(RADIUS).width(1).color(colors.border),
                    ..container::Style::default()
                }
            })
            .into()
    } else {
        let mut button = button(inner)
            .padding(PADDING)
            .style(move |theme: &Theme, status| {
                let hovered = matches!(status, button::Status::Hovered | button::Status::Pressed);
                let colors = pill_colors(theme, selected, hovered && !selected);
                let alpha = if status == button::Status::Disabled {
                    0.5
                } else {
                    1.0
                };
                button::Style {
                    background: Some(colors.background.scale_alpha(alpha).into()),
                    text_color: colors.text.scale_alpha(alpha),
                    border: border::rounded(RADIUS)
                        .width(1)
                        .color(colors.border.scale_alpha(alpha)),
                    ..button::Style::default()
                }
            });
        if let Some(message) = on_press.filter(|_| !disabled) {
            button = button.on_press(message);
        }
        button.into()
    };
    if tag.moderated {
        crate::widgets::tooltip::tooltip_for(
            element,
            t(MODERATED_HINT),
            iced::widget::tooltip::Position::Top,
        )
        .into()
    } else {
        element
    }
}

/// `.tagClear`: the X and "Clear" after the selected tags.
pub fn clear_button<'a, M: Clone + 'a>(on_press: M) -> Element<'a, M> {
    button(
        row![
            glyph(IconName::X, 12.0, |theme: &Theme| theme
                .colors()
                .text_primary_muted),
            text(t(super::toolbar::CLEAR))
                .size(SIZE)
                .line_height(Pixels(LINE))
                .font(FONT_SANS_SEMIBOLD),
        ]
        .spacing(GAP)
        .align_y(Center),
    )
    .padding(PADDING)
    .on_press(on_press)
    .style(|theme: &Theme, status| {
        let colors = theme.colors();
        let hovered = matches!(status, button::Status::Hovered | button::Status::Pressed);
        button::Style {
            background: hovered.then(|| colors.background_modifier_hover.into()),
            text_color: if hovered {
                colors.text_primary
            } else {
                colors.text_primary_muted
            },
            border: border::rounded(RADIUS)
                .width(1)
                .color(iced::Color::TRANSPARENT),
            ..button::Style::default()
        }
    })
    .into()
}
