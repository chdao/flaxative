//! The stream tile's HUD: the info pill ("1080p 30 FPS") and the LIVE badge in their voice
//! tile tone (`fork:fluxer_app/src/features/voice/components/StreamInfoPill.{tsx,module.css}`,
//! `features/ui/components/LiveBadge.{tsx,module.css}`, `.liveBadgeOnVoiceTile`).
//!
//! The sidebar's LIVE badge (its default tone) is Screen share 22's `widgets::live_badge`;
//! the tile tone is drawn here until both exist on one branch.

use flaxative_i18n::{msg, t, tf};
use iced::widget::text::Wrapping;
use iced::widget::{Row, container, text};
use iced::{Color, Length, Padding, Pixels, Shadow, Vector, border};

use super::{VOICE_HUD_BORDER, VOICE_TEXT_STRONG};
use crate::Element;
use crate::theme::Theme;
use crate::theme::fonts::FONT_SANS_SEMIBOLD;
use crate::theme::palette;

/// `LIVE_DESCRIPTOR`, shown upper case (`text-transform: uppercase`).
pub const LIVE: &str = msg!("Live");
/// `SCREEN_SHARING_DESCRIPTOR`: the badge's tooltip.
pub const SCREEN_SHARING: &str = msg!("Screen sharing");

/// `.liveBadge { background-color: rgb(220 38 38) }`.
pub const LIVE_RED: Color = palette::voice_call::LIVE_RED;
/// `.pillOnTile`, `.liveBadgeOnVoiceTile`: `height: 1.25rem`, `padding: 0 0.375rem`,
/// `border-radius: 0.4375rem`, `font-size: 0.625rem`.
pub const HEIGHT: f32 = 20.0;
const PADDING_X: f32 = 6.0;
const RADIUS: f32 = 7.0;
const TEXT: f32 = 10.0;
/// `.containerOnTile { gap: 0.25rem }`.
const GAP: f32 = 4.0;

/// `RESOLUTION_LABELS` of the heights `getClosestResolutionHeight` picks from, in its order.
const TRACK_HEIGHTS: [(u32, &str); 6] = [
    (480, "480p"),
    (240, "240p"),
    (720, "720p"),
    (1080, "1080p"),
    (1440, "1440p"),
    (2160, "4K"),
];
/// `RESOLUTION_LABEL_HEIGHTS` of `formatScreenShareResolutionLabel`.
const TARGET_HEIGHTS: [u32; 5] = [480, 720, 1080, 1440, 2160];

/// The label of a received stream of `height` pixels: the closest of the usual heights
/// (`getClosestResolutionHeight`; ties go to the first in its list).
#[must_use]
pub fn track_resolution(height: u32) -> &'static str {
    let mut best = TRACK_HEIGHTS[0];
    for candidate in TRACK_HEIGHTS {
        if candidate.0.abs_diff(height) < best.0.abs_diff(height) {
            best = candidate;
        }
    }
    best.1
}

/// The pill of a received stream of `width` × `height` pixels, with the frame rate when it
/// is known (`StreamInfoPill` with a track's info).
///
/// A 16:9 stream (within 1 %) is named by the closest usual height, as the original does
/// (`getClosestResolutionHeight`). Any other shape is named by its real size, `{w}×{h}`
/// (#876, a deviation): the closest height names an ultrawide share one step below the
/// setting it was sent at (a 3440×1440 monitor shared at 1080p arrives as 1920×800, "720p";
/// at 1440p as 2560×1068, "1080p"), which reads as a downgrade that did not happen.
#[must_use]
pub fn track_label(width: u32, height: u32, fps: Option<u32>) -> String {
    let resolution = if is_16_9(width, height) {
        track_resolution(height).to_owned()
    } else {
        format!("{width}×{height}")
    };
    match fps.filter(|fps| *fps > 0) {
        Some(fps) => with_fps(&resolution, fps),
        None => resolution,
    }
}

/// Within 1 % of 16:9 (`formatScreenShareResolutionLabel`'s test).
fn is_16_9(width: u32, height: u32) -> bool {
    if height == 0 {
        return false;
    }
    #[expect(clippy::cast_precision_loss, reason = "frame sizes are small integers")]
    let aspect = width as f32 / height as f32;
    (aspect / (16.0 / 9.0) - 1.0).abs() <= 0.01
}

/// `formatScreenShareResolutionLabel`: `{height}p` for a 16:9 size of a usual height,
/// otherwise `{width}×{height}`.
#[must_use]
pub fn target_resolution(width: u32, height: u32) -> String {
    if is_16_9(width, height) && TARGET_HEIGHTS.contains(&height) {
        format!("{height}p")
    } else {
        format!("{width}×{height}")
    }
}

/// `RESOLUTION_WITH_FPS_DESCRIPTOR`: `{resolution} {fps} FPS`.
#[must_use]
pub fn with_fps(resolution: &str, fps: u32) -> String {
    tf!(
        msg!("{resolution} {fps} FPS"),
        resolution = resolution,
        fps = fps
    )
}

/// The HUD of a stream tile: the pill with `label` when there is one, then the LIVE badge.
pub fn view<'a, M: 'a>(label: Option<&str>) -> Element<'a, M> {
    let pill = label.map(|label| hud_chip(label.to_owned(), Color::BLACK));
    Row::new()
        .spacing(GAP)
        .height(HEIGHT)
        .push(pill)
        .push(live_badge())
        .into()
}

/// `StreamInfoPill` with `showLiveBadge={false}`: the pill alone (the focused stream's
/// header).
pub fn pill<'a, M: 'a>(label: &str) -> Element<'a, M> {
    hud_chip(label.to_owned(), Color::BLACK)
}

/// `LiveBadge` with `tone="voice_tile"`.
pub fn live_badge<'a, M: 'a>() -> Element<'a, M> {
    hud_chip(t(LIVE).to_uppercase(), LIVE_RED)
}

fn hud_chip<'a, M: 'a>(label: String, background: Color) -> Element<'a, M> {
    container(
        text(label)
            .size(TEXT)
            .line_height(Pixels(TEXT * 1.2))
            .font(FONT_SANS_SEMIBOLD)
            .wrapping(Wrapping::None)
            .color(VOICE_TEXT_STRONG),
    )
    .center_y(Length::Fixed(HEIGHT))
    .padding(Padding {
        left: PADDING_X,
        right: PADDING_X,
        ..Padding::ZERO
    })
    .style(move |_theme: &Theme| container::Style {
        background: Some(background.into()),
        border: border::rounded(RADIUS).width(1.0).color(VOICE_HUD_BORDER),
        shadow: hud_shadow(),
        ..container::Style::default()
    })
    .into()
}

/// `--voice-hud-material-shadow: 0 0.125rem 0.375rem rgba(0, 0, 0, 0.24)`.
pub(super) fn hud_shadow() -> Shadow {
    Shadow {
        color: palette::shadow(0.24),
        offset: Vector::new(0.0, 2.0),
        blur_radius: 6.0,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn received_streams_take_the_closest_height() {
        assert_eq!(track_resolution(1080), "1080p");
        assert_eq!(track_resolution(1050), "1080p");
        assert_eq!(track_resolution(650), "720p");
        // 600 is as far from 480 as from 720: the first of the list wins.
        assert_eq!(track_resolution(600), "480p");
        // 360 is as far from 480 as from 240: the first of the list wins.
        assert_eq!(track_resolution(360), "480p");
        assert_eq!(track_resolution(4000), "4K");
        assert_eq!(track_label(1280, 720, Some(30)), "720p 30 FPS");
        assert_eq!(track_label(1280, 720, Some(0)), "720p");
        assert_eq!(track_label(1280, 720, None), "720p");
        // 16:9 at an unusual height still takes the closest one, as the original.
        assert_eq!(track_label(1866, 1050, None), "1080p");
    }

    /// #876: a 3440×1440 monitor shared at 1080p, 1440p and Source is sent as 1920×802,
    /// 2560×1070 and 3440×1440 and arrives as 1920×800, 2560×1068 and 3440×1440 (measured
    /// with `run.sh --chain --setting`); by the closest height those read "720p", "1080p"
    /// and "1440p", one step below each setting. They are named by their size instead.
    #[test]
    fn received_streams_of_another_shape_are_named_by_their_size() {
        assert_eq!(track_resolution(800), "720p");
        assert_eq!(track_resolution(1068), "1080p");
        assert_eq!(track_label(1920, 800, None), "1920×800");
        assert_eq!(track_label(2560, 1068, None), "2560×1068");
        assert_eq!(track_label(1920, 802, None), "1920×802");
        assert_eq!(track_label(2560, 1070, None), "2560×1070");
        assert_eq!(track_label(3440, 1440, None), "3440×1440");
        assert_eq!(track_label(3840, 1600, Some(60)), "3840×1600 60 FPS");
        assert_eq!(track_label(1920, 1046, None), "1920×1046");
        assert_eq!(track_label(1728, 1080, None), "1728×1080");
        assert_eq!(track_label(1920, 1080, None), "1080p");
        assert_eq!(track_label(2560, 1440, None), "1440p");
        assert_eq!(track_label(0, 0, None), "0×0");
    }

    #[test]
    fn targets_name_16_9_heights_only() {
        assert_eq!(target_resolution(1920, 1080), "1080p");
        assert_eq!(target_resolution(1280, 720), "720p");
        assert_eq!(target_resolution(1440, 1080), "1440×1080");
        assert_eq!(target_resolution(1920, 1000), "1920×1000");
        assert_eq!(target_resolution(0, 0), "0×0");
        assert_eq!(with_fps("1080p", 30), "1080p 30 FPS");
    }
}
