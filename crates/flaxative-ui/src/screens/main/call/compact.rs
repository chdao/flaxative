//! The compact call over the voice channel's chat: who is in the call as a row of avatars,
//! and the control bar under them
//! (`fork:fluxer_app/src/features/voice/components/{CompactVoiceCallView.module.css,compact_voice_call_view/CompactVoiceCallViewInner.tsx}`,
//! the audio-only layout: `.audioAvatarList`).

use iced::widget::tooltip::Position;
use iced::widget::{Row, column, container};
use iced::{Fill, Length, Padding};

use super::tile::TileModel;
use super::{CallModel, Message, VOICE_SURFACE_0, control_bar};
use crate::Element;
use crate::theme::Theme;
use crate::widgets::avatar;
use crate::widgets::speaking_ring::{ring_width, speaking_ring};
use crate::widgets::tooltip::tooltip_for;

/// `--compact-call-height` defaults to 320 px.
pub const HEIGHT: f32 = 320.0;
/// `.audioAvatarList`: `clamp(44px, min(width, content height) × 0.18, 88px)`.
const AVATAR_SHARE: f32 = 0.18;
const AVATAR_RANGE: (f32, f32) = (44.0, 88.0);
/// `--voice-participant-avatar-gap: clamp(8px, height × 0.024, 16px)`.
const AVATAR_GAP: f32 = 8.0;
/// `--compact-call-control-padding-top`/`-bottom`: `clamp(16px, 4 %, 24px)` at 320 px.
const BAR_PADDING: f32 = 16.0;

/// The avatars' edge in a compact view `width` wide.
#[must_use]
pub fn avatar_size(width: f32) -> f32 {
    let (low, high) = AVATAR_RANGE;
    (width.min(HEIGHT) * AVATAR_SHARE).clamp(low, high)
}

/// The compact view of `call`, [`HEIGHT`] high.
pub fn view<'a>(call: &CallModel, media: &super::super::media::State) -> Element<'a, Message> {
    let tiles: Vec<(TileModel, super::tile::Face)> = call
        .tiles
        .iter()
        .cloned()
        .zip(super::faces(call, media))
        .collect();
    let avatars = iced::widget::responsive(move |size| {
        let edge = avatar_size(size.width);
        let row = tiles.iter().fold(
            Row::new().spacing(AVATAR_GAP + ring_width(edge) * 2.0),
            |row, (tile, source)| row.push(face(tile, source.avatar.clone(), edge)),
        );
        container(row).center(Fill).into()
    });
    container(column![
        container(avatars).width(Fill).height(Fill),
        container(control_bar::view(&call.controls))
            .center_x(Fill)
            .padding(Padding {
                top: BAR_PADDING,
                bottom: BAR_PADDING,
                ..Padding::ZERO
            }),
    ])
    .width(Fill)
    .height(Length::Fixed(HEIGHT))
    .style(|_theme: &Theme| container::Style {
        background: Some(VOICE_SURFACE_0.into()),
        ..container::Style::default()
    })
    .into()
}

fn face<'a>(tile: &TileModel, source: avatar::Source, edge: f32) -> Element<'a, Message> {
    let avatar = speaking_ring(
        avatar::view_on(source, edge, None, VOICE_SURFACE_0),
        edge,
        tile.speaking,
    );
    tooltip_for(avatar, &tile.name, Position::Top).into()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn avatars_scale_with_the_width() {
        assert!((avatar_size(1000.0) - 57.6).abs() < 1e-3);
        assert!((avatar_size(200.0) - 44.0).abs() < 1e-3);
    }
}
