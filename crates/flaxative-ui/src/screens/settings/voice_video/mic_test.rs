//! "Mic test" (`fork:fluxer_app/src/features/user/components/modals/tabs/components/
//! MicTestSection.tsx` and `.module.css`): a bar with the level meter on the left and a square
//! play/stop button on the right. While the test runs the microphone is looped to the
//! speakers with the current settings, through the voice-activity gate a call would use: what
//! comes back is what the others would hear.
//!
//! The meter turns to the brand colour while the gate is open and stays muted below it. With
//! a gate, it shows what the gate compares (its input's loudest 2.5 ms, before the gate and
//! the input volume), and a thin mark shows the level the gate opens at, on the same scale:
//! the fill reaching the mark is the gate opening (a Flaxative addition, Charles 2026-11-27;
//! the original's meter has no mark). The gate closes again once the level has stayed below
//! 70 % of the mark for 180 ms, so the fill stays in the brand colour for that hangover.
//!
//! - A manual threshold ("Activity threshold") is marked whether the test runs or not, and
//!   moves as the slider does; a click or a drag on the meter sets it.
//! - The automatic one (the voice profile, "Auto-set activity threshold") follows the room's
//!   noise floor: it is marked where the engine has it while the test runs, and moves with
//!   it; "Automatic" is noted next to the meter.
//! - Without a gate (push-to-talk, the studio profile, a stereo microphone) there is no mark
//!   and the meter shows what leaves the chain, as the original's.

use flaxative_core::machine::MachineVoice;
use flaxative_core::voice::{
    GateThreshold, MAX_VAD_THRESHOLD, VoiceSettingChange, gate_threshold, gate_threshold_rms,
};
use flaxative_i18n::{msg, t};
use iced::widget::{column, container, responsive, row, slider, space, stack, svg, text};
use iced::{Background, Border, Center, Color, Fill, Padding, border};

use super::{BODY_SIZE, Message, section};
use crate::Element;
use crate::theme::icons::{self, IconName};
use crate::theme::{Theme, palette};

/// The section's title (`MIC_TEST_DESCRIPTOR`).
pub const TITLE: &str = msg!("Mic test");
/// The button's tooltips.
pub const START: &str = msg!("Start mic test");
pub const STOP: &str = msg!("Stop mic test");
/// The threshold mark's tooltip.
pub const THRESHOLD_TIP: &str = msg!("Activity threshold");
/// Next to the meter while the threshold follows the room.
pub const AUTOMATIC: &str = msg!("Automatic");
/// What the settings search finds the section by, besides its title: the threshold it
/// shows.
pub const KEYWORDS: [&str; 5] = [
    msg!("Microphone test"),
    msg!("Sensitivity"),
    msg!("Mic sensitivity"),
    msg!("Voice detection"),
    msg!("Activity threshold"),
];

/// The meter's scale: positions are thousandths of its width.
pub const SCALE: u16 = 1000;
/// The quietest level the meter shows, in dBFS; anything lower is an empty meter.
const FLOOR_DB: f32 = -60.0;
/// `.actionButton { width: 2.5rem; height: 2.5rem }`.
const BUTTON: f32 = 40.0;
const GLYPH: f32 = 16.0;
/// The meter's height.
const METER_HEIGHT: f32 = 8.0;
/// The threshold mark: a line this wide, as high as the layer around the meter.
const MARK_WIDTH: f32 = 2.0;
const MARK_HEIGHT: f32 = 16.0;
/// What the pointer finds the mark (and its tooltip) in, around the line.
const MARK_HOVER: f32 = 8.0;

/// What the mic test shows.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct MicTestModel {
    /// The test runs.
    pub testing: bool,
    /// How full the meter is, 0–[`SCALE`]; 0 while the test does not run.
    pub level: u16,
    /// The voice-activity gate lets the signal through (always, without a gate).
    pub gate_open: bool,
    /// Where the gate's threshold is marked, 0–[`SCALE`] on the meter's scale; `None` when
    /// there is no gate, or an automatic one that has not measured the room.
    pub threshold: Option<u16>,
    /// The threshold follows the room ("Automatic" is noted).
    pub automatic: bool,
    /// The threshold is the "Activity threshold" slider's: a click or a drag on the meter
    /// sets it.
    pub adjustable: bool,
}

/// Computes the mic test from the voice store.
#[must_use]
pub fn model(voice: &MachineVoice) -> MicTestModel {
    let level = voice.input_level.filter(|_| voice.mic_test);
    let gate = gate_threshold(&voice.settings);
    // With a gate the meter shows what the gate compares, as the engine reports it.
    let reported = level
        .and_then(|level| level.gate)
        .filter(|_| gate.is_some());
    let threshold = match gate {
        None => None,
        Some(GateThreshold::Manual { threshold_rms }) => Some(meter_position(threshold_rms)),
        Some(GateThreshold::Auto) => reported.map(|gate| meter_position(gate.threshold_rms)),
    };
    MicTestModel {
        testing: voice.mic_test,
        level: level.map_or(0, |level| {
            meter_position(reported.map_or(level.rms, |gate| gate.level_rms))
        }),
        gate_open: level.is_some_and(|level| level.gate_open),
        threshold,
        automatic: gate == Some(GateThreshold::Auto),
        adjustable: matches!(gate, Some(GateThreshold::Manual { .. })),
    }
}

/// Where an RMS level sits on the meter, 0–[`SCALE`]: -60 dBFS and below is empty, 0 dBFS
/// full, in decibels between. The fill and the threshold mark both use it.
#[must_use]
pub fn meter_position(rms: f32) -> u16 {
    if rms.is_nan() || rms <= 0.0 {
        return 0;
    }
    let db = 20.0 * rms.log10();
    let fraction = ((db - FLOOR_DB) / -FLOOR_DB).clamp(0.0, 1.0);
    #[expect(
        clippy::cast_possible_truncation,
        clippy::cast_sign_loss,
        reason = "clamped to 0..=SCALE"
    )]
    let position = (fraction * f32::from(SCALE)).round() as u16;
    position
}

/// The "Activity threshold" slider value whose threshold is marked nearest to `position`
/// on the meter (a click or a drag on it).
#[must_use]
pub fn slider_for_position(position: u16) -> u8 {
    (0..=MAX_VAD_THRESHOLD)
        .min_by_key(|&value| meter_position(gate_threshold_rms(value)).abs_diff(position))
        .unwrap_or(MAX_VAD_THRESHOLD)
}

/// Draws the section.
pub fn view<'a>(model: &MicTestModel) -> Element<'a, Message> {
    let (glyph, message) = if model.testing {
        (IconName::Stop, Message::StopMicTest)
    } else {
        (IconName::Play, Message::StartMicTest)
    };
    let button = iced::widget::button(
        container(
            svg(icons::svg(glyph))
                .width(GLYPH)
                .height(GLYPH)
                .style(palette::svg::icon),
        )
        .center(Fill),
    )
    .width(BUTTON)
    .height(BUTTON)
    .padding(0)
    .on_press(message)
    .style(if model.testing {
        palette::button::secondary
    } else {
        palette::button::primary
    });
    let tooltip = crate::widgets::tooltip::tooltip_for(
        button,
        t(if model.testing { STOP } else { START }),
        iced::widget::tooltip::Position::Top,
    );
    let mut bar_row = row![meter(*model)].spacing(10).align_y(Center);
    if model.automatic {
        bar_row = bar_row.push(
            text(t(AUTOMATIC))
                .size(BODY_SIZE - 1.0)
                .style(palette::text::muted),
        );
    }
    let bar = container(bar_row.push(tooltip))
        // `.bar { padding: 0.75rem; border-radius: 0.5rem }`
        .padding(12)
        .width(Fill)
        .style(bar_style);
    section(t(TITLE), None, Some(bar.into()))
}

/// The level meter: a rail with the level filled in, the threshold marked over it, and on a
/// manual threshold an invisible slider over both that sets it. Laid out at its width, so
/// the fill and the mark are placed on one scale.
fn meter<'a>(model: MicTestModel) -> Element<'a, Message> {
    let content = responsive(move |size| {
        let width = size.width;
        let mut layers = stack![
            container(rail(width * fraction(model.level), model.gate_open)).center_y(MARK_HEIGHT)
        ];
        if model.adjustable {
            layers = layers.push(
                slider(0..=SCALE, model.threshold.unwrap_or(0), |position| {
                    Message::Set(VoiceSettingChange::VadThreshold(slider_for_position(
                        position,
                    )))
                })
                .height(MARK_HEIGHT)
                .style(invisible_slider),
            );
        }
        if let Some(threshold) = model.threshold {
            layers = layers.push(mark(width * fraction(threshold), width));
        }
        layers.width(Fill).height(MARK_HEIGHT).into()
    });
    column![content].width(Fill).height(MARK_HEIGHT).into()
}

/// A position on the meter as a fraction of its width.
fn fraction(position: u16) -> f32 {
    f32::from(position.min(SCALE)) / f32::from(SCALE)
}

/// The rail, filled `filled` pixels from the left: brand while the gate is open, muted
/// otherwise.
fn rail<'a>(filled: f32, gate_open: bool) -> Element<'a, Message> {
    let fill = container(space())
        .width(filled)
        .height(METER_HEIGHT)
        .style(move |theme: &Theme| {
            let colors = theme.colors();
            container::Style {
                background: Some(Background::Color(if gate_open {
                    colors.brand_primary
                } else {
                    colors.text_tertiary
                })),
                border: Border::default().rounded(theme.tokens().radii.full),
                ..container::Style::default()
            }
        });
    container(if filled > 0.0 {
        Element::from(fill)
    } else {
        space().into()
    })
    .width(Fill)
    .height(METER_HEIGHT)
    .style(|theme: &Theme| container::Style {
        background: Some(theme.colors().background_tertiary.into()),
        border: Border::default().rounded(theme.tokens().radii.full),
        ..container::Style::default()
    })
    .into()
}

/// The threshold mark: a thin line whose middle is `x` pixels into a meter `width` wide,
/// with its tooltip on a slightly wider area around it that stays inside the meter.
fn mark<'a>(x: f32, width: f32) -> Element<'a, Message> {
    let left = (x - MARK_HOVER / 2.0).clamp(0.0, (width - MARK_HOVER).max(0.0));
    let line = container(
        container(space())
            .width(MARK_WIDTH)
            .height(MARK_HEIGHT)
            .style(|theme: &Theme| container::Style {
                background: Some(theme.colors().text_primary.into()),
                border: border::rounded(1.0),
                ..container::Style::default()
            }),
    )
    .padding(Padding {
        left: (x - left - MARK_WIDTH / 2.0).clamp(0.0, MARK_HOVER - MARK_WIDTH),
        ..Padding::ZERO
    })
    .width(MARK_HOVER)
    .height(MARK_HEIGHT);
    let hover = crate::widgets::tooltip::tooltip_for(
        line,
        t(THRESHOLD_TIP),
        iced::widget::tooltip::Position::Top,
    );
    container(hover)
        .padding(Padding {
            left,
            ..Padding::ZERO
        })
        .width(Fill)
        .height(MARK_HEIGHT)
        .into()
}

/// A slider that draws nothing: the meter under it is what shows.
fn invisible_slider(_theme: &Theme, _status: slider::Status) -> slider::Style {
    slider::Style {
        rail: slider::Rail {
            backgrounds: (
                Background::Color(Color::TRANSPARENT),
                Background::Color(Color::TRANSPARENT),
            ),
            width: 0.0,
            border: Border::default(),
        },
        handle: slider::Handle {
            shape: slider::HandleShape::Rectangle {
                width: 0,
                border_radius: 0.0.into(),
            },
            background: Background::Color(Color::TRANSPARENT),
            border_width: 0.0,
            border_color: Color::TRANSPARENT,
        },
    }
}

/// `.bar { border: 0.0625rem solid var(--background-modifier-accent);
/// background: var(--background-secondary) }`.
fn bar_style(theme: &Theme) -> container::Style {
    let colors = theme.colors();
    container::Style {
        border: Border {
            color: colors.background_modifier_accent,
            width: 1.0,
            radius: 8.0.into(),
        },
        ..palette::container::secondary(theme)
    }
}

#[cfg(test)]
mod tests {
    use super::{SCALE, meter_position, slider_for_position};
    use flaxative_core::voice::{MAX_VAD_THRESHOLD, gate_threshold_rms};

    #[test]
    fn meter_spans_sixty_decibels() {
        assert_eq!(meter_position(0.0), 0);
        assert_eq!(meter_position(f32::NAN), 0);
        assert_eq!(meter_position(0.001), 0);
        assert_eq!(meter_position(0.01), 333);
        assert_eq!(meter_position(0.1), 667);
        assert_eq!(meter_position(1.0), SCALE);
        assert_eq!(meter_position(4.0), SCALE);
    }

    #[test]
    fn a_position_on_the_meter_is_the_slider_value_marked_there() {
        for value in [0, 1, 10, 25, 50, 51, 75, 99, MAX_VAD_THRESHOLD] {
            let position = meter_position(gate_threshold_rms(value));
            let found = slider_for_position(position);
            assert_eq!(
                meter_position(gate_threshold_rms(found)),
                position,
                "{value} is marked at {position}, which gives {found}"
            );
        }
        // Left of the quietest threshold and right of the loudest: the ends.
        assert_eq!(slider_for_position(0), 0);
        assert_eq!(slider_for_position(SCALE), MAX_VAD_THRESHOLD);
    }
}
