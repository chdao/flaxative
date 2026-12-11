//! The call view's corner controls, bottom right: the focused stream's volume and "Enter
//! fullscreen" / "Exit fullscreen" (spec §10 "Focus layout";
//! `fork:fluxer_app/src/features/voice/components/{VoiceCallCornerControls.tsx,FocusedStreamVolumeControl.tsx}`,
//! `.fullscreenButtonWrap` of `VoiceCallView.module.css:1330-1360`).
//!
//! A focused camera (Camera spec §10.3) gets the same controls without the volume: a camera
//! has no sound of its own ([`super::corner_volume`]).
//!
//! "Pop out call" is omitted (spec §1). The original's volume control opens a slider from
//! its button; here the slider sits beside the speaker, in the same black material.

use flaxative_i18n::{msg, t};
use fluxer_proto::stream::StreamKey;
use iced::widget::tooltip::Position;
use iced::widget::{Row, button, container, svg};
use iced::{Center, Color, Padding, Shadow, Vector, border};

use super::stream_tile::{STREAM_VOLUME, StreamAudio};
use super::{Message, VOICE_TEXT_STRONG};
use crate::Element;
use crate::theme::Theme;
use crate::theme::icons::{self, IconName};
use crate::theme::palette;
use crate::widgets::slider;
use crate::widgets::tooltip::tooltip_for;

/// `ENTER_FULLSCREEN_DESCRIPTOR`, `EXIT_FULLSCREEN_DESCRIPTOR`.
pub const ENTER_FULLSCREEN: &str = msg!("Enter fullscreen");
pub const EXIT_FULLSCREEN: &str = msg!("Exit fullscreen");

/// `.fullscreenButtonWrap button`: `2.625rem` square, `border-radius: 0.875rem`,
/// `border: 0.0625rem solid rgba(255, 255, 255, 0.12)`, `#000`; `gap: var(--spacing-2)`.
pub const BUTTON: f32 = 42.0;
const RADIUS: f32 = 14.0;
const BORDER: Color = palette::on_dark(0.12);
const GAP: f32 = 8.0;
/// The header icon buttons' 1.25 rem icons.
const ICON: f32 = 20.0;
/// The slider beside the speaker.
const SLIDER_WIDTH: f32 = 96.0;
/// `inset-inline-end: clamp(1rem, 2vw, 2rem)`, `bottom: 0.75rem`.
pub const INSET_RIGHT: f32 = 16.0;
pub const INSET_BOTTOM: f32 = 12.0;

/// The focused stream's sound, for the volume control.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Volume {
    pub key: StreamKey,
    pub audio: StreamAudio,
}

/// How wide the corner controls are, with the volume control or without.
#[must_use]
pub fn width(volume: bool) -> f32 {
    if volume {
        BUTTON + GAP + (BUTTON - 2.0) + SLIDER_WIDTH
    } else {
        BUTTON
    }
}

/// The fullscreen button's label: what a click does.
#[must_use]
pub fn fullscreen_label(fullscreen: bool) -> &'static str {
    t(if fullscreen {
        EXIT_FULLSCREEN
    } else {
        ENTER_FULLSCREEN
    })
}

/// The corner controls: the volume of the focused stream when it has sound (never for a
/// focused camera), then the fullscreen button.
pub fn view<'a>(fullscreen: bool, volume: Option<&Volume>) -> Element<'a, Message> {
    let volume = volume.map(|volume| {
        let key = volume.key.clone();
        let muted = volume.audio.muted;
        let speaker = button(
            container(glyph(if muted {
                IconName::SpeakerSlash
            } else {
                IconName::SpeakerHigh
            }))
            .center(BUTTON - 2.0),
        )
        .width(BUTTON - 2.0)
        .height(BUTTON - 2.0)
        .padding(0)
        .on_press(Message::SetStreamMuted {
            key: key.clone(),
            muted: !muted,
        })
        .style(|_theme: &Theme, _status| button::Style::default());
        let slider = container(slider::percent(volume.audio.volume, 200, move |percent| {
            Message::SetStreamVolume {
                key: key.clone(),
                percent,
            }
        }))
        .width(SLIDER_WIDTH)
        .center_y(BUTTON - 2.0)
        .padding(Padding {
            left: 4.0,
            right: 12.0,
            ..Padding::ZERO
        });
        tooltip_for(
            container(Row::new().align_y(Center).push(speaker).push(slider))
                .height(BUTTON)
                .style(material),
            t(STREAM_VOLUME),
            Position::Top,
        )
    });
    let label = fullscreen_label(fullscreen);
    let toggle = button(
        container(glyph(if fullscreen {
            IconName::CornersIn
        } else {
            IconName::CornersOut
        }))
        .center(BUTTON - 2.0),
    )
    .width(BUTTON)
    .height(BUTTON)
    .padding(0)
    .on_press(Message::ToggleFullscreen)
    .style(move |theme: &Theme, status| {
        let style = material(theme);
        let hovered = matches!(status, button::Status::Hovered | button::Status::Pressed);
        button::Style {
            // A hovered button is a little lighter.
            background: if hovered {
                Some(palette::voice_call::MATERIAL_HOVER.into())
            } else {
                style.background
            },
            border: style.border,
            shadow: style.shadow,
            text_color: VOICE_TEXT_STRONG,
            ..button::Style::default()
        }
    });
    Row::new()
        .spacing(GAP)
        .align_y(Center)
        .push(volume)
        .push(tooltip_for(toggle, label, Position::Top))
        .into()
}

fn glyph<'a>(name: IconName) -> Element<'a, Message> {
    svg(icons::svg(name))
        .width(ICON)
        .height(ICON)
        .style(|_theme: &Theme, _| svg::Style {
            color: Some(VOICE_TEXT_STRONG),
        })
        .into()
}

/// `#000` with the light border and `0 0.1875rem 0.625rem rgba(0, 0, 0, 0.26)`.
fn material(_theme: &Theme) -> container::Style {
    container::Style {
        background: Some(Color::BLACK.into()),
        border: border::rounded(RADIUS).width(1.0).color(BORDER),
        shadow: Shadow {
            color: palette::shadow(0.26),
            offset: Vector::new(0.0, 3.0),
            blur_radius: 10.0,
        },
        text_color: Some(VOICE_TEXT_STRONG),
        ..container::Style::default()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn label_says_what_a_click_does() {
        assert_eq!(fullscreen_label(false), "Enter fullscreen");
        assert_eq!(fullscreen_label(true), "Exit fullscreen");
    }
}
