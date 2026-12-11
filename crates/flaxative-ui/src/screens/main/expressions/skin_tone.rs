//! The skin tone selector (`emoji_picker/SkinToneSelector.tsx`, `EmojiPicker.module.css`
//! `.skinTonePicker*`): a 1.5 rem button showing 👏 in the current tone; pressed, a column
//! of the six tones (the current one first) unfolds over it, and choosing one sets it
//! (`UserAction::SetSkinTone`, synced through the store's preferences).

use flaxative_core::{App, Auth};
use flaxative_emoji::SkinTone;
use flaxative_i18n::{msg, t};
use iced::widget::{Column, button as iced_button, container, space};
use iced::{Fill, Padding};

use super::Message;
use super::emoji_grid::{SKIN_BUTTON, clap};
use crate::Element;
use crate::screens::main::media;
use crate::theme::Theme;
use crate::widgets::emoji::{self, EmojiImages};

/// `.skinTonePickerItem { width: 2rem; padding: 0.25rem }`.
const ITEM: f32 = 32.0;
/// `.skinTonePickerOptions { height: 12rem }`.
pub const OPTIONS_HEIGHT: f32 = 192.0;

/// The tones in the order the column lists them: the current one, then the others
/// (`[skinTone, ...['', ...SKIN_TONE_SURROGATES].filter(s => s !== skinTone)]`).
#[must_use]
pub fn options(current: SkinTone) -> Vec<SkinTone> {
    std::iter::once(current)
        .chain(SkinTone::ALL.into_iter().filter(|tone| *tone != current))
        .collect()
}

/// `SKIN_TONE_LABELS`: each choice's accessible name.
#[must_use]
pub fn label(tone: SkinTone) -> &'static str {
    t(match tone {
        SkinTone::Default => msg!("Default skin tone"),
        SkinTone::Light => msg!("Light skin tone"),
        SkinTone::MediumLight => msg!("Medium-light skin tone"),
        SkinTone::Medium => msg!("Medium skin tone"),
        SkinTone::MediumDark => msg!("Medium-dark skin tone"),
        SkinTone::Dark => msg!("Dark skin tone"),
    })
}

fn picture<'a>(
    app: &'a App,
    tone: SkinTone,
    size: f32,
    media: &'a media::State,
) -> Element<'a, Message> {
    match &app.session.auth {
        Auth::LoggedIn { endpoints, .. } => {
            let images = EmojiImages {
                images: &media.images,
                endpoints,
                elapsed: media.elapsed,
                animate: false,
            };
            emoji::view(&clap(tone), size, &images, false)
        }
        _ => space().width(size).height(size).into(),
    }
}

/// The button in the search bar.
pub fn button<'a>(app: &'a App, tone: SkinTone, media: &'a media::State) -> Element<'a, Message> {
    iced_button(picture(app, tone, SKIN_BUTTON, media))
        .width(SKIN_BUTTON)
        .height(SKIN_BUTTON)
        .padding(0)
        .on_press(Message::SkinTones(true))
        .style(|_: &Theme, _| iced::widget::button::Style::default())
        .into()
}

/// The unfolded choices, as the layer over the header (`.skinTonePickerOptions`: 4 px above
/// and right of the button).
pub fn options_view<'a>(
    app: &'a App,
    current: SkinTone,
    media: &'a media::State,
    top: f32,
    right: f32,
) -> Element<'a, Message> {
    let mut list = Column::new();
    for tone in options(current) {
        list = list.push(
            iced_button(container(picture(app, tone, 24.0, media)).center(ITEM))
                .width(ITEM)
                .height(ITEM)
                .padding(0)
                .on_press(Message::SkinTone(tone))
                .style(|theme: &Theme, status| iced::widget::button::Style {
                    background: matches!(
                        status,
                        iced::widget::button::Status::Hovered
                            | iced::widget::button::Status::Pressed
                    )
                    .then(|| theme.colors().background_modifier_hover.into()),
                    ..iced::widget::button::Style::default()
                }),
        );
    }
    let card = container(list)
        .height(OPTIONS_HEIGHT)
        .style(|theme: &Theme| {
            let colors = theme.colors();
            container::Style {
                background: Some(colors.background_secondary.into()),
                border: iced::Border {
                    color: colors.background_modifier_accent,
                    width: 1.0,
                    radius: 4.0.into(),
                },
                ..container::Style::default()
            }
        });
    container(card)
        .width(Fill)
        .align_x(iced::alignment::Horizontal::Right)
        .align_y(iced::alignment::Vertical::Top)
        .padding(Padding {
            top,
            right,
            ..Padding::ZERO
        })
        .into()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn every_tone_once() {
        for tone in SkinTone::ALL {
            let listed = options(tone);
            assert_eq!(listed.len(), 6);
            assert_eq!(listed[0], tone);
            for other in SkinTone::ALL {
                assert_eq!(listed.iter().filter(|t| **t == other).count(), 1);
            }
        }
    }
}
